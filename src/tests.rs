//! 《政变》规则、信息隔离、确定性与整局验收。

use super::*;
use crate::{
    cards::Role::{self, *},
    state::Stage,
};
use alloc::collections::{BTreeMap, BTreeSet};
use serde_json::{Value, json};

/// 原生测试提供可复制的随机流；正式对局始终使用宿主随机源。
#[derive(Clone, Copy)]
struct Seed(u64);

impl PluginRng for Seed {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
}

fn players(n: u32) -> Vec<RoomPlayer> {
    (1..=n)
        .map(|seat_no| RoomPlayer {
            id: format!("p{seat_no}"),
            display_name: format!("{seat_no} 号"),
            player_type: PlayerType::LocalHuman,
            seat_no,
        })
        .collect()
}

fn init(seats: Vec<RoomPlayer>, seed: u64) -> Result<InitGameOutput, AbiError> {
    CoupReformation.init_game(
        InitGameInput {
            room_id: "court".into(),
            config: json!({"starter":1}),
            players: seats,
            rng_seed: seed,
        },
        &mut Seed(seed),
    )
}

fn action(kind: &str, payload: Value) -> GameAction {
    GameAction {
        action_type: kind.into(),
        payload,
        client_req_id: None,
        expected_phase_seq: None,
    }
}

fn viewer(id: &str, access: ViewerAccess) -> ViewerContext {
    ViewerContext {
        viewer_id: id.into(),
        role_id: None,
        team_id: None,
        access,
    }
}

struct Game {
    b: Board,
    rng: Seed,
}

impl Game {
    fn room(n: u32, seed: u64, config: Value) -> Self {
        let mut rng = Seed(seed);
        let out = CoupReformation.init_game(InitGameInput {
            room_id:"court".into(), players:players(n), config, rng_seed:seed,
        }, &mut rng).unwrap();
        Self { b:Board::decode(out.state.data).unwrap(), rng }
    }
    fn state(&self) -> PluginState {
        PluginState {
            data: self.b.encode().unwrap(),
            phase: self.b.phase(),
            identities: BTreeMap::new(),
        }
    }
    fn act(&mut self, kind: &str, payload: Value) -> Vec<NewEvent> {
        let a = action(kind, payload);
        let i = self.b.active().unwrap();
        self.b
            .validate(self.b.id(i), &a)
            .unwrap_or_else(|why| panic!("{:?}: {a:?}: {why}", self.b.stage));
        let mut events = vec![];
        self.b.apply(&a, &mut self.rng, &mut events);
        events
    }
    fn pick(&mut self, kind: &str, value: &str) -> Vec<NewEvent> {
        self.act(kind, json!({"choice":value}))
    }
    fn target(&mut self, kind: &str, id: &str) -> Vec<NewEvent> {
        self.act(kind, json!({"target_id":id}))
    }
    fn card(&mut self, kind: &str, id: &str) -> Vec<NewEvent> {
        self.act(kind, json!({"card_id":id}))
    }
    fn pass_claim(&mut self) {
        while matches!(self.b.stage, Stage::Challenge { .. }) {
            self.act("pass", json!({}));
        }
    }
    fn pass_all(&mut self) {
        while matches!(self.b.stage, Stage::Challenge { .. } | Stage::Block { .. }) {
            self.act("pass", json!({}));
        }
    }
    fn first_card(&mut self, kind: &str) -> Vec<NewEvent> {
        let i = self.b.active().unwrap();
        let id = self
            .b
            .offers(i)
            .into_iter()
            .find(|o| o.key == kind)
            .unwrap()
            .values[0]
            .clone();
        self.card(kind, &id)
    }
    fn setup(n: u32, reform: bool, finance: Role, envoy: Role, seed: u64) -> Self {
        let mut g = Self::room(n, seed, json!({
            "mode": if reform { "custom_reform" } else { "custom_classic" },
            "starter":1, "finance":finance.key(), "envoy":envoy.key()
        }));
        if reform { g.pick("allegiance", "loyalist"); }
        g
    }
    fn classic() -> Self {
        Self::setup(3, false, Duke, Ambassador, 57)
    }
    fn is_legal(&self, actor: &str, kind: &str, payload: Value) -> bool {
        self.b.validate(actor, &action(kind, payload)).is_ok()
    }
    /// 从本局实际牌池重排起手牌，使测试局面满足各角色的实物张数。
    fn arrange(&mut self, hands: &[[Role; 2]]) {
        let mut stock = core::mem::take(&mut self.b.deck);
        for s in &mut self.b.seats {
            stock.append(&mut s.hand);
        }
        for (s, roles) in self.b.seats.iter_mut().zip(hands) {
            for &role in roles {
                let pos = stock
                    .iter()
                    .position(|c| c.role == role)
                    .expect("配牌超过角色实物数量");
                s.hand.push(stock.remove(pos));
            }
        }
        for s in &mut self.b.seats {
            while s.hand.len() < 2 {
                s.hand.push(stock.pop().unwrap());
            }
        }
        self.b.deck = stock;
    }
    fn view(&self, v: &ViewerContext) -> ProjectedView {
        CoupReformation
            .project_view(ProjectViewInput {
                state: self.state(),
                viewer: v.clone(),
            })
            .unwrap()
    }
    fn present(&self, events: &[NewEvent], v: &ViewerContext) -> Presentation {
        let step_events = events
            .iter()
            .enumerate()
            .filter(|(_, e)| match &e.visibility {
                VisibilityScope::Public => true,
                VisibilityScope::Players { targets } => {
                    v.access == ViewerAccess::Player && targets.contains(&v.viewer_id)
                }
                _ => false,
            })
            .map(|(i, e)| GameEvent {
                seq: 10 + i as u64,
                created_at_ms: 0,
                event_type: e.event_type.clone(),
                actor_id: e.actor_id.clone(),
                payload: e.payload.clone(),
                visibility: e.visibility.clone(),
            })
            .collect();
        CoupReformation
            .project_presentation(ProjectPresentationInput {
                state: self.state(),
                viewer: v.clone(),
                step_events,
            })
            .unwrap()
            .unwrap()
    }
}

#[test]
fn seats_are_validated_after_removing_the_gm_and_act_in_seat_order() {
    let mut s = players(2);
    s.reverse();
    s.push(RoomPlayer {
        id: "gm".into(),
        display_name: "主持".into(),
        seat_no: 0,
        player_type: PlayerType::Gm,
    });
    let out = init(s, 1).unwrap();
    assert_eq!(out.state.phase.active_speaker_id.as_deref(), Some("p1"));
    assert_eq!(out.state.identities.len(), 2);
    for n in [0, 1, 11] {
        assert!(init(players(n), 1).is_err());
    }
    for bad in 0..6 {
        let mut s = players(3);
        match bad {
            0 => s[1].id = "p1".into(),
            1 => s[1].seat_no = 1,
            2 => s[1].seat_no = 0,
            3 => s[1].display_name = "  ".into(),
            4 => s[1].id.clear(),
            _ => s[1].player_type = PlayerType::Npc,
        }
        assert!(init(s, 1).is_err());
    }
}

#[test]
fn player_counts_match_the_printed_deck_and_faction_setup() {
    for n in 2..=10 {
        let g = Game::setup(n, true, Duke, Inquisitor, 109);
        let copies = match n {
            2..=6 => 3,
            7 | 8 => 4,
            _ => 5,
        };
        assert_eq!(g.b.deck.len(), copies * 5 - 2 * n as usize);
        let mut by_role = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for card in
            g.b.deck
                .iter()
                .chain(g.b.seats.iter().flat_map(|s| s.hand.iter()))
        {
            assert!(ids.insert(&card.id));
            *by_role.entry(card.role).or_insert(0) += 1;
        }
        for r in [Duke, Assassin, Contessa, Captain, Inquisitor] {
            assert_eq!(by_role[&r], copies);
        }
        for (i, s) in g.b.seats.iter().enumerate() {
            assert_eq!(s.hand.len(), 2);
            assert_eq!(s.coins, if n == 2 && i == 0 { 1 } else { 2 });
            assert_eq!(s.reformist, i % 2 == 1);
        }
    }
}

#[test]
fn two_player_draft_uses_three_separate_sets_and_hides_both_choices() {
    let mut g = Game::room(2, 12, json!({"starter":2, "draft":true}));
    assert_eq!((g.b.seats[0].coins, g.b.seats[1].coins), (2, 1));
    assert_eq!(g.b.active(), Some(1));
    for set in [&g.b.seats[0].hand, &g.b.seats[1].hand, &g.b.deck] {
        assert_eq!(set.iter().map(|c| c.role).collect::<BTreeSet<_>>().len(), 5);
    }
    let a = g.b.seats[1].hand[0].clone();
    let b = g.b.seats[0].hand[1].clone();
    assert!(!g.is_legal("p2", "draft", json!({"card_id":b.id})));
    g.card("draft", &a.id);
    assert!(
        !serde_json::to_string(&g.view(&viewer("p1", ViewerAccess::Player)))
            .unwrap()
            .contains(&a.id)
    );
    g.card("draft", &b.id);
    assert_eq!(g.b.deck.len(), 3);
    assert!(g.b.seats[1].hand.contains(&a) && g.b.seats[0].hand.contains(&b));
    assert_eq!(g.b.active(), Some(1));
    assert_eq!(g.b.stage, Stage::Turn);
}

#[test]
fn charges_and_targets_are_checked_by_the_same_rules_as_the_table() {
    let mut g = Game::classic();
    assert!(!g.is_legal("p1", "assassinate", json!({"target_id":"p2"})));
    assert!(!g.is_legal("p2", "income", json!({})));
    assert!(!g.is_legal("p1", "income", json!({"extra":1})));
    g.b.seats[0].coins = 10;
    assert_eq!(g.b.offers(0).len(), 1);
    assert_eq!(g.b.offers(0)[0].key, "coup");
    assert!(!g.is_legal("p1", "coup", json!({"target_id":"p1"})));
    g.target("coup", "p3");
    assert_eq!(g.b.seats[0].coins, 3);
    assert_eq!(g.b.active(), Some(2));
    let other = g.b.seats[0].hand[0].id.clone();
    assert!(!g.is_legal("p3", "lose", json!({"card_id":other})));
    g.first_card("lose");
    assert_eq!(g.b.active(), Some(1));
}

#[test]
fn the_table_keeps_the_public_claim_across_passes_and_names_the_challenger() {
    let mut g = Game::classic();
    g.arrange(&[[Duke, Captain], [Contessa, Duke], [Assassin, Ambassador]]);
    g.b.seats[0].coins = 3;
    let declared = g.target("assassinate", "p2");
    let audience = viewer("audience", ViewerAccess::Spectator);
    let claim = "1 号 声称是刺客，要支付 3 币刺杀 2 号";
    let label = format!("质疑窗口 · {claim}");
    for v in [viewer("p1", ViewerAccess::Player), viewer("p2", ViewerAccess::Player), audience.clone()] {
        let cues = g.present(&declared, &v).cues;
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].kind, MotionKind::Phase);
        assert_eq!(cues[0].title.as_deref(), Some("行动宣称"));
        assert_eq!(cues[0].detail, Some(format!("{claim}。")));
        assert_eq!(g.view(&v).public_state["phase_label"], label);
    }
    g.act("speak", json!({"content":"让我想想"}));
    assert!(g.act("pass", json!({})).is_empty());
    g.b = Board::decode(g.b.encode().unwrap()).unwrap();
    assert_eq!(g.view(&audience).public_state["phase_label"], label);
    let challenge = g.act("challenge", json!({}));
    let text = format!("3 号 提出质疑 · {claim}");
    let cues = g.present(&challenge, &audience).cues;
    assert_eq!(cues[0].title.as_deref(), Some("提出质疑"));
    assert_eq!(cues[0].detail, Some(format!("{text}。")));
    assert_eq!(g.view(&audience).public_state["phase_label"], text);
    g.act("concede", json!({}));
    let outcome = g.view(&audience).public_state["phase_label"].clone();
    assert!(outcome.as_str().unwrap().contains("认败"));
    assert!(!outcome.as_str().unwrap().contains("提出质疑"));
}

#[test]
fn block_challenge_identifies_the_blocker_and_not_the_initial_claimant() {
    let mut g = Game::setup(2, false, Duke, Ambassador, 81);
    let audience = viewer("audience", ViewerAccess::Spectator);
    g.b.seats[0].coins = 3;
    g.target("assassinate", "p2");
    g.pass_claim();
    assert!(g.view(&audience).public_state["phase_label"].as_str().unwrap().contains("刺杀 2 号"));
    let block = g.pick("block", "contessa");
    let claim = "2 号 声称以女爵阻止 1 号 的刺杀";
    assert_eq!(g.present(&block, &audience).cues[0].title.as_deref(), Some("阻止宣称"));
    assert_eq!(g.view(&audience).public_state["phase_label"], format!("质疑窗口 · {claim}"));
    let challenge = g.act("challenge", json!({}));
    assert_eq!(g.present(&challenge, &audience).cues[0].detail, Some(format!("1 号 提出质疑 · {claim}。")));
    assert_eq!(g.view(&audience).public_state["phase_label"], format!("1 号 提出质疑 · {claim}"));
}

#[test]
fn declarations_distinguish_regular_actions_and_negative_claims() {
    let mut g = Game::setup(2, true, Bureaucrat, Inquisitor, 27);
    let audience = viewer("audience", ViewerAccess::Spectator);
    let convert = g.act("convert_self", json!({}));
    let cues = g.present(&convert, &audience).cues;
    assert_eq!(cues[0].title.as_deref(), Some("行动宣告"));
    assert_eq!(cues[1].kind, MotionKind::Flip);
    let embezzle = g.act("embezzle", json!({}));
    let cues = g.present(&embezzle, &audience).cues;
    assert_eq!(cues[0].title.as_deref(), Some("行动宣称"));
    assert!(cues[0].detail.as_ref().unwrap().contains("声称没有官僚"));
    g.act("challenge", json!({}));
    assert!(g.view(&audience).public_state["phase_label"].as_str().unwrap().contains("没有官僚"));
}

#[test]
fn concession_survives_the_last_flip_and_victory_in_every_public_view() {
    let mut g = Game::setup(2, false, Duke, Ambassador, 81);
    g.arrange(&[[Captain, Duke], [Contessa, Duke]]);
    g.b.seats[1].coins = 3;
    g.b.turn = 1;
    let lost = g.b.seats[1].hand.pop().unwrap();
    g.b.seats[1].lost.push(lost);
    g.target("assassinate", "p1");
    g.act("challenge", json!({}));
    let events = g.act("concede", json!({}));
    let viewers = [
        viewer("p1", ViewerAccess::Player),
        viewer("p2", ViewerAccess::Player),
        viewer("audience", ViewerAccess::Spectator),
        viewer("replay", ViewerAccess::AuthorizedReplay),
    ];
    let ruling = "2 号 认败，1 号 的质疑成立";
    for v in &viewers {
        let view = g.view(v);
        let motion = g.present(&events, v);
        assert_eq!(motion.cues.len(), 1);
        assert_eq!(motion.cues[0].kind, MotionKind::Phase);
        assert_eq!(motion.cues[0].detail.as_deref(), Some("2 号 认败，1 号 的质疑成立。"));
        assert!(view.public_state["phase_label"].as_str().unwrap().contains(ruling));
        assert!(!view.public_state["phase_label"].as_str().unwrap().contains("女爵"));
        assert!(view.public_state["summary"].as_str().unwrap().contains("选择一张"));
    }
    g.b = Board::decode(g.b.encode().unwrap()).unwrap();
    g.first_card("lose");
    for v in &viewers {
        let view = g.view(v);
        let summary = view.public_state["summary"].as_str().unwrap();
        assert!(summary.contains(ruling));
        assert!(summary.contains("2 号 翻开女爵，被流放"));
        assert!(summary.contains("1 号 是唯一仍有势力的玩家"));
        assert_eq!(summary.matches("认败").count(), 1);
        assert_eq!(view.public_state["last_result"], g.b.victory().unwrap().summary);
    }
}

#[test]
fn next_declaration_clears_the_ruling_but_speech_does_not() {
    let mut g = Game::classic();
    let audience = viewer("audience", ViewerAccess::Spectator);
    g.act("tax", json!({}));
    g.act("challenge", json!({}));
    g.act("concede", json!({}));
    g.first_card("lose");
    g.act("speak", json!({"content":"轮到我了"}));
    let label = g.view(&audience).public_state["phase_label"].clone();
    assert!(label.as_str().unwrap().contains("上轮"));
    assert!(label.as_str().unwrap().contains("认败"));
    g.act("income", json!({}));
    assert!(g.view(&audience).public_state.get("phase_label").is_none());
    let mut legacy = g.b.encode().unwrap();
    legacy.as_object_mut().unwrap().remove("ruling");
    assert!(Board::decode(legacy).unwrap().ruling.is_empty());
}

#[test]
fn public_proof_and_block_show_the_ruling_without_revealing_the_redraw() {
    let mut g = Game::setup(2, false, Duke, Ambassador, 83);
    g.arrange(&[[Assassin, Captain], [Contessa, Ambassador]]);
    g.b.seats[0].coins = 3;
    g.target("assassinate", "p2");
    g.pass_claim();
    g.pick("block", "contessa");
    g.act("challenge", json!({}));
    let proof = g.first_card("prove");
    let audience = viewer("audience", ViewerAccess::Spectator);
    let cues = g.present(&proof, &audience).cues;
    assert_eq!(cues[0].kind, MotionKind::Phase);
    assert!(cues[0].detail.as_ref().unwrap().contains("女爵自证"));
    assert!(cues[0].detail.as_ref().unwrap().contains("1 号 质疑失败"));
    assert!(cues[0].group < cues[1].group);
    assert_eq!(cues[1].kind, MotionKind::Move);
    assert_eq!(cues[2].kind, MotionKind::Shuffle);
    let blocked = g.first_card("lose");
    let cues = g.present(&blocked, &audience).cues;
    assert_eq!(cues.last().unwrap().title.as_deref(), Some("阻止生效"));
    let label = g.view(&audience).public_state["phase_label"].clone();
    assert!(label.as_str().unwrap().contains("行动被阻止"));
    assert!(!label.as_str().unwrap().contains("大使"));
}

#[test]
fn a_bluff_can_be_declared_and_a_successful_challenge_refunds_assassination() {
    let mut g = Game::classic();
    g.arrange(&[[Duke, Contessa], [Captain, Assassin]]);
    g.b.seats[0].coins = 3;
    g.target("assassinate", "p2");
    g.act("challenge", json!({}));
    let wrong = g.b.seats[0].hand[0].id.clone();
    assert!(!g.is_legal("p1", "prove", json!({"card_id":wrong})));
    g.act("concede", json!({}));
    assert!(g.view(&viewer("p1", ViewerAccess::Player)).public_state["summary"]
        .as_str().unwrap().contains("已退回 3 币"));
    g.first_card("lose");
    assert_eq!(g.b.seats[0].coins, 3);
    assert_eq!(g.b.seats[0].lost.len(), 1);
    assert_eq!(g.b.seats[1].hand.len(), 2);
    assert_eq!(g.b.active(), Some(1));
}

#[test]
fn a_contessa_block_spends_the_fee_and_a_false_block_can_cost_two_influences() {
    for caught in [false, true] {
        let mut g = Game::classic();
        g.arrange(&[[Assassin, Duke], [Ambassador, Captain]]);
        g.b.seats[0].coins = 3;
        g.target("assassinate", "p2");
        g.pass_claim();
        g.pick("block", "contessa");
        if caught {
            g.act("pass", json!({}));
            g.act("challenge", json!({}));
            g.act("concede", json!({}));
            let target = viewer("p2", ViewerAccess::Player);
            let first = g.view(&target);
            assert!(first.public_state["summary"].as_str().unwrap().contains("须再翻一张"));
            let old = g.b.seats[1].hand[0].id.clone();
            g.first_card("lose");
            g.b = Board::decode(g.b.encode().unwrap()).unwrap();
            let second = g.view(&target);
            assert!(second.public_state["summary"].as_str().unwrap().contains("不重复扣费"));
            assert!(!g.is_legal("p2", "lose", json!({"card_id":old})));
            assert_eq!(g.b.seats[0].coins, 0);
            g.first_card("lose");
            assert!(g.view(&target).allowed_actions.is_empty());
            assert!(!g.is_legal("p2", "income", json!({})));
            assert_eq!(g.b.seats[1].lost.len(), 2);
            assert_eq!(g.b.seats[1].coins, 0);
            assert_eq!(g.b.active(), Some(2));
        } else {
            g.pass_claim();
            assert_eq!(g.b.seats[1].lost.len(), 0);
            assert_eq!(g.b.active(), Some(1));
        }
        assert_eq!(g.b.seats[0].coins, 0);
    }
}

#[test]
fn challenging_a_real_assassin_replaces_proof_then_resolves_the_original_action() {
    let mut g = Game::classic();
    g.arrange(&[[Assassin, Duke], [Captain, Ambassador]]);
    g.b.seats[0].coins = 3;
    g.target("assassinate", "p2");
    g.act("challenge", json!({}));
    let proof = g.first_card("prove");
    assert!(
        proof.iter().any(|e| e.visibility == VisibilityScope::Public
            && e.payload["roles"] == json!(["assassin"]))
    );
    assert_eq!(g.b.seats[0].hand.len(), 2);
    g.first_card("lose");
    g.act("pass", json!({}));
    g.first_card("lose");
    assert_eq!(g.b.seats[1].lost.len(), 2);
    assert_eq!(g.b.seats[0].coins, 0);
}

#[test]
fn the_thief_takes_coins_before_a_false_blocker_returns_the_remainder() {
    let mut g = Game::classic();
    let card = g.b.seats[1].hand.pop().unwrap();
    g.b.seats[1].lost.push(card);
    g.b.seats[1].coins = 5;
    g.target("steal", "p2");
    g.pass_claim();
    g.pick("block", "ambassador");
    g.act("challenge", json!({}));
    g.act("concede", json!({}));
    g.first_card("lose");
    assert_eq!((g.b.seats[0].coins, g.b.seats[1].coins), (4, 0));
    assert_eq!(g.b.turn, 2);
    let mut g = Game::classic();
    g.b.seats[1].coins = 1;
    g.target("steal", "p2");
    g.pass_all();
    assert_eq!((g.b.seats[0].coins, g.b.seats[1].coins), (3, 0));
}

#[test]
fn reform_restricts_hostile_actions_and_aid_blocks_until_only_one_faction_lives() {
    let mut g = Game::setup(4, true, Duke, Inquisitor, 31);
    g.b.seats[0].coins = 8;
    for k in ["coup", "steal", "assassinate"] {
        assert!(!g.is_legal("p1", k, json!({"target_id":"p3"})));
        assert!(g.is_legal("p1", k, json!({"target_id":"p2"})));
    }
    for k in ["inspect", "convert_other"] {
        assert!(g.is_legal("p1", k, json!({"target_id":"p3"})));
    }
    g.act("aid", json!({}));
    assert_eq!(g.b.active(), Some(1));
    g.act("pass", json!({}));
    assert_eq!(g.b.active(), Some(3));
    g.act("pass", json!({}));
    g.target("convert_other", "p4");
    assert_eq!(g.b.reserve, 2);
    assert_eq!(g.b.seats[1].coins, 0);
    g.act("convert_self", json!({}));
    assert_eq!(g.b.reserve, 3);
    assert_eq!(g.b.seats[2].coins, 1);
    for s in &mut g.b.seats {
        s.reformist = false;
    }
    g.b.seats[3].coins = 8;
    for k in ["coup", "steal", "assassinate"] {
        assert!(g.is_legal("p4", k, json!({"target_id":"p1"})));
    }
    g.act("aid", json!({}));
    assert_eq!(g.b.active(), Some(0));
    g.pick("block", "duke");
    g.pass_claim();
    assert_eq!(g.b.seats[3].coins, 8);
}

#[test]
fn embezzlement_may_be_conceded_or_proved_with_every_live_card() {
    for fiscal in [Duke, Bureaucrat, Speculator] {
        for has_fiscal in [false, true] {
            let mut g = Game::setup(3, true, fiscal, Inquisitor, 8);
            g.arrange(&[[Captain, if has_fiscal { fiscal } else { Assassin }]]);
            g.b.reserve = 5;
            g.act("embezzle", json!({}));
            g.act("challenge", json!({}));
            assert!(g.is_legal("p1", "concede", json!({})));
            assert_eq!(g.is_legal("p1", "prove_absence", json!({})), !has_fiscal);
            if has_fiscal {
                g.act("concede", json!({}));
                g.first_card("lose");
                assert_eq!(g.b.reserve, 5);
                assert_eq!(g.b.seats[0].coins, 2);
            } else {
                let ev = g.act("prove_absence", json!({}));
                let proof = ev.iter().find(|e| e.event_type == "claim_proved").unwrap();
                assert_eq!(proof.payload["roles"], json!(["captain", "assassin"]));
                assert_eq!(g.b.seats[0].hand.len(), 2);
                g.first_card("lose");
                assert_eq!(g.b.reserve, 0);
                assert_eq!(g.b.seats[0].coins, 7);
            }
        }
    }
}

#[test]
fn changing_art_is_optional_and_the_court_uses_one_face_per_role() {
    let mut g = Game::room(3, 42, json!({"alternate":true,"starter":1}));
    let repeat = Game::room(3, 42, json!({"alternate":true,"starter":1}));
    assert_eq!(g.b.alt_art, repeat.b.alt_art);
    let images: Value = serde_json::from_str(include_str!("../ui_schema.json")).unwrap();
    for (r, n) in Role::ALTERNATES {
        for v in 1..=n {
            let id = format!("{}_alt_{v}", r.key());
            assert!(images["assets"]["images"][&id].as_str().is_some());
        }
        assert_ne!(g.b.face(r), r.key());
    }
    g.arrange(&[[Duke, Duke]]);
    let face = g.b.face(Duke);
    let v = g.view(&viewer("p1", ViewerAccess::Player));
    let (_, zones) = table_scene(&v);
    let hand = zones.iter().find(|z| z.id == "hand").unwrap();
    assert!(hand.cards.iter().all(|c| c.asset_id == face));
    assert_ne!(hand.cards[0].instance_id, hand.cards[1].instance_id);
    assert!(!g.is_legal("p1", "toggle_artwork", json!({})));
    assert_eq!(Game::classic().b.face(Duke), "duke");
}

#[test]
fn influence_loss_traces_the_card_only_in_the_owners_view() {
    let mut g = Game::classic();
    g.b.seats[0].coins = 7;
    g.target("coup", "p2");
    let c = g.b.seats[1].hand[0].clone();
    let owner = viewer("p2", ViewerAccess::Player);
    let before = g.view(&owner);
    let (_, before_zones) = table_scene(&before);
    let hand = before_zones.iter().find(|z| z.id == "hand").unwrap();
    assert!(
        hand.cards
            .iter()
            .any(|t| t.instance_id.as_deref() == Some(&c.id)
                && before.allowed_actions.iter().any(|a| a.action_type == "lose"))
    );
    let events = g.card("lose", &c.id);
    let dest = BoardAnchor::instance("lost:p2:0");
    for v in [
        owner.clone(),
        viewer("p1", ViewerAccess::Player),
        viewer("audience", ViewerAccess::Spectator),
    ] {
        let mine = v == owner;
        let motion = g.present(&events, &v);
        let cue = &motion.cues[0];
        assert_eq!(
            cue.from,
            Some(if mine {
                BoardAnchor::instance(&c.id)
            } else {
                BoardAnchor::seat("p2")
            })
        );
        assert_eq!(cue.to.as_ref(), Some(&dest));
        assert_eq!(cue.face, Some(CardFace::Up));
        assert_eq!(
            serde_json::to_string(&motion).unwrap().contains(&c.id),
            mine
        );
        let after = g.view(&v);
        assert_eq!(after.public_state["seats"][1]["influence"], 1);
        assert!(after.public_state.get("role_names").is_none());
        assert!(after.public_state["alive_ids"].is_array());
        assert!(!serde_json::to_string(&after).unwrap().contains(&c.id));
        let (after_seats, _) = table_scene(&after);
        let shown = &after_seats[1].shown;
        assert_eq!(shown[0].instance_id.as_deref(), Some("lost:p2:0"));
        assert_eq!(shown[0].asset_id, c.role.key());
    }
    assert!(
        events
            .iter()
            .filter(|e| e.visibility == VisibilityScope::Public)
            .all(|e| !e.payload.to_string().contains(&c.id))
    );
}

#[test]
fn opening_hand_references_the_actual_court_and_keeps_card_ids_private() {
    for g in [
        Game::classic(),
        Game::room(2, 12, json!({"mode":"custom_classic","finance":"bureaucrat","envoy":"jester","draft":true})),
    ] {
        let spectator = g.view(&viewer("audience", ViewerAccess::Spectator));
        assert_eq!(spectator.private_state, json!({}));
        for seat in &g.b.seats {
            let owner = g.view(&viewer(&seat.info.actor_id, ViewerAccess::Player));
            assert_eq!(owner.public_state, spectator.public_state);
            let hand = owner.private_state["hand"].as_array().unwrap();
            assert_eq!(hand.len(), seat.hand.len());
            for (entry, card) in hand.iter().zip(&seat.hand) {
                let index = entry["role_index"].as_u64().unwrap() as usize;
                assert_eq!(owner.public_state["court_roles"][index], card.role.key());
                assert_eq!(entry["card_id"], card.id);
                assert!(!serde_json::to_string(&spectator).unwrap().contains(&card.id));
            }
        }
    }
}

#[test]
fn inspector_sees_the_chosen_role_and_replacement_draw_precedes_the_shuffle() {
    for replace in [false, true] {
        let mut g = Game::setup(3, true, Duke, Inquisitor, 89);
        g.arrange(&[[Assassin, Duke], [Captain, Contessa], [Inquisitor, Duke]]);
        g.target("inspect", "p2");
        g.pass_claim();
        let card = g.b.seats[1].hand[1].clone();
        let before = g.b.clone();
        let events = g.card("show_card", &card.id);
        let inspector = viewer("p1", ViewerAccess::Player);
        let rival = viewer("p3", ViewerAccess::Player);
        let spectator = viewer("audience", ViewerAccess::Spectator);
        let mut other = Game {
            b: before,
            rng: g.rng,
        };
        let other_id = other.b.seats[1].hand[0].id.clone();
        let other_events = other.card("show_card", &other_id);
        for v in [&rival, &spectator] {
            assert_eq!(g.view(v), other.view(v));
            let m = g.present(&events, v);
            assert_eq!(m, other.present(&other_events, v));
            assert_eq!(m.cues.len(), 1);
            assert_eq!(m.cues[0].face, Some(CardFace::Down));
            assert_eq!(
                m.cues[0].subject,
                Some(MotionSubject::asset("back", Some("暗交势力牌".into())))
            );
        }
        let v = g.view(&inspector);
        let index = v.private_state["last_inspection"]["role_index"].as_u64().unwrap() as usize;
        assert_eq!(v.public_state["court_roles"][index], "contessa");
        assert!(!serde_json::to_string(&v).unwrap().contains(&card.id));
        let m = g.present(&events, &inspector);
        assert!(
            m.cues
                .iter()
                .any(|c| c.kind == MotionKind::Peek && c.face == Some(CardFace::Up))
        );
        assert_eq!(
            m.cues.last().unwrap().to,
            Some(BoardAnchor::slot("secret_drawer"))
        );
        let observer_view = g.view(&spectator);
        assert_eq!(observer_view.private_state, json!({}));
        assert!(observer_view.allowed_actions.is_empty());
        assert!(
            observer_view
                .ui_directives
                .iter()
                .all(|d| !matches!(d, UiDirective::SecretDrawer { .. }))
        );
        let replacement = g.act(if replace { "replace" } else { "let_keep" }, json!({}));
        assert_eq!(g.b.seats[1].hand.contains(&card), !replace);
        assert_eq!(g.b.deck.contains(&card), replace);
        assert_eq!(
            replacement
                .iter()
                .any(|e| e.event_type == "influence_received"
                    && e.visibility
                        == VisibilityScope::Players {
                            targets: vec!["p2".into()]
                        }),
            replace
        );
        assert_eq!(g.b.seats[1].hand.len(), 2);
    }
}

#[test]
fn ambassador_and_inquisitor_return_only_live_influence_after_drawing() {
    for (envoy, draw_count) in [(Ambassador, 2), (Inquisitor, 1)] {
        let mut g = Game::setup(3, false, Duke, envoy, 6);
        let lost = g.b.seats[0].hand.pop().unwrap();
        g.b.seats[0].lost.push(lost.clone());
        let court = g.b.deck.len();
        g.act("exchange", json!({}));
        g.pass_claim();
        assert_eq!(g.b.deck.len(), court - draw_count);
        assert_eq!(g.b.seats[0].hand.len(), 1 + draw_count);
        assert!(!g.is_legal("p1", "return_court", json!({"card_id":lost.id})));
        for _ in 0..draw_count {
            let ev = g.first_card("return_court");
            let m = g.present(&ev, &viewer("audience", ViewerAccess::Spectator));
            assert_eq!(m.cues[0].face, Some(CardFace::Down));
            assert_eq!(m.cues[0].to, Some(BoardAnchor::pile("court")));
        }
        assert_eq!(g.b.seats[0].hand.len(), 1);
        assert_eq!(g.b.deck.len(), court);
        assert_eq!(g.b.turn, 1);
    }
}

#[test]
fn promoted_finance_roles_replace_duke_and_apply_their_printed_payments() {
    let mut g = Game::setup(3, true, Bureaucrat, Inquisitor, 2);
    assert!(!g.is_legal("p1", "tax", json!({})));
    g.act("patronage", json!({}));
    g.pass_claim();
    assert_eq!(g.b.seats[0].coins, 5);
    assert!(!g.is_legal("p1", "gift", json!({"target_id":"p1"})));
    g.target("gift", "p3");
    assert_eq!((g.b.seats[0].coins, g.b.seats[2].coins), (4, 3));
    for balance in [0, 3, 8] {
        let mut g = Game::setup(3, false, Speculator, Ambassador, 2);
        g.b.seats[0].coins = balance;
        g.act("speculate", json!({}));
        g.pass_claim();
        assert_eq!(g.b.seats[0].coins, balance + balance.min(5));
    }
    let mut g = Game::setup(3, false, Speculator, Jester, 3);
    g.b.seats[0].coins = 7;
    g.act("speculate", json!({}));
    g.act("challenge", json!({}));
    g.act("concede", json!({}));
    g.first_card("lose");
    assert_eq!((g.b.seats[0].coins, g.b.seats[1].coins), (0, 9));
}

#[test]
fn jester_exchanges_in_order_and_a_block_protects_only_the_targets_cards() {
    for blocked in [false, true] {
        let mut g = Game::setup(4, true, Duke, Jester, 81);
        let court = g.b.deck.len();
        assert!(g.is_legal("p1", "juggle", json!({"target_id":"p3"})));
        g.target("juggle", "p3");
        g.pass_claim();
        if blocked {
            g.pick("block", "jester");
            g.pass_claim();
        } else {
            g.act("pass", json!({}));
        }
        if !blocked {
            let lent = g.b.seats[2].hand[0].clone();
            let events = g.card("lend", &lent.id);
            assert_eq!(g.b.seats[0].hand.len(), 4);
            assert!(events.iter().any(|e| e.visibility
                == VisibilityScope::Players {
                    targets: vec!["p1".into()]
                }
                && e.payload["card_id"] == lent.id));
            let sender = g.present(&events, &viewer("p3", ViewerAccess::Player));
            let recipient = g.present(&events, &viewer("p1", ViewerAccess::Player));
            let audience = g.present(&events, &viewer("audience", ViewerAccess::Spectator));
            assert_eq!(sender.cues[0].from, Some(BoardAnchor::instance(&lent.id)));
            assert_eq!(recipient.cues[0].to, Some(BoardAnchor::instance(&lent.id)));
            assert_eq!(audience.cues[0].from, Some(BoardAnchor::seat("p3")));
            assert_eq!(audience.cues[0].to, Some(BoardAnchor::seat("p1")));
            for m in [sender, recipient, audience] {
                assert_eq!(m.cues[0].face, Some(CardFace::Down));
            }
            assert!(!g.is_legal("p1", "give_back", json!({"card_id":lent.id})));
        }
        g.first_card("return_court");
        if !blocked {
            g.first_card("give_back");
        }
        assert_eq!(g.b.deck.len(), court);
        assert_eq!(g.b.turn, 1);
        assert!(g.b.seats.iter().all(|s| s.hand.len() == 2));
    }
}

#[test]
fn new_viewer_or_replay_cannot_see_deck_order_and_privileged_views_remain_read_only() {
    let g = Game::classic();
    let mut swapped = Game {
        b: g.b.clone(),
        rng: g.rng,
    };
    swapped.b.deck.reverse();
    for (id, access) in [
        ("p1", ViewerAccess::Player),
        ("p2", ViewerAccess::Player),
        ("aud", ViewerAccess::Spectator),
        ("god", ViewerAccess::AuthorizedReplay),
        ("obs", ViewerAccess::AuthorizedSpectator),
        ("gm", ViewerAccess::GameMaster),
    ] {
        let v = viewer(id, access);
        assert_eq!(g.view(&v), swapped.view(&v));
        if access != ViewerAccess::Player {
            assert!(g.view(&v).allowed_actions.is_empty());
        }
        if matches!(access, ViewerAccess::Player | ViewerAccess::Spectator) {
            for s in &g.b.seats {
                if s.info.actor_id != id {
                    for c in &s.hand {
                        assert!(!serde_json::to_string(&g.view(&v)).unwrap().contains(&c.id));
                    }
                }
            }
        }
    }
}

#[test]
fn fixed_seeds_replay_the_same_actions_draws_and_visible_results() {
    let mut a = Game::setup(4, true, Duke, Inquisitor, 55);
    let mut b = Game::setup(4, true, Duke, Inquisitor, 55);
    assert_eq!(a.b.encode().unwrap(), b.b.encode().unwrap());
    for (k, p) in [
        ("exchange", json!({})),
        ("pass", json!({})),
        ("pass", json!({})),
        ("pass", json!({})),
    ] {
        assert_eq!(a.act(k, p.clone()), b.act(k, p));
        assert_eq!(a.rng.0, b.rng.0);
    }
    assert_eq!(a.first_card("return_court"), b.first_card("return_court"));
    assert_eq!(a.b.encode().unwrap(), b.b.encode().unwrap());
    assert_eq!(a.rng.0, b.rng.0);
    assert_ne!(a.b.deck, Game::setup(4, true, Duke, Inquisitor, 56).b.deck);
}

#[test]
fn all_court_combinations_and_player_counts_finish_with_exactly_one_winner() {
    for n in 2..=10 {
        for fiscal in [Duke, Bureaucrat, Speculator] {
            for envoy in [Ambassador, Inquisitor, Jester] {
                for reform in [false, true] {
                    let seed = n as u64 * 91 + (fiscal as u64) * 7 + envoy as u64;
                    let mut g = Game::setup(n, reform, fiscal, envoy, seed);
                    let total = g.b.deck.len() + 2 * n as usize;
                    let mut chooser = Seed(seed);
                    for step in 0..450 {
                        let Some(i) = g.b.active() else { break };
                        let offers = g.b.offers(i);
                        assert!(!offers.is_empty(), "{:?}", g.b.stage);
                        // 先遍历真实可选分支，再让超时兜底接管残局。
                        let a = if step < 70 {
                            let o = &offers[chooser.gen_range_usize(0..offers.len())];
                            let mut a = o.first();
                            if let Some(f) = o.field {
                                a.payload[f] =
                                    json!(o.values[chooser.gen_range_usize(0..o.values.len())]);
                            }
                            a
                        } else {
                            g.b.fallback(g.b.id(i)).unwrap()
                        };
                        g.act(&a.action_type, a.payload);
                        let ids: BTreeSet<_> =
                            g.b.deck
                                .iter()
                                .chain(g.b.seats.iter().flat_map(|s| s.hand.iter().chain(&s.lost)))
                                .map(|c| &c.id)
                                .collect();
                        assert_eq!(ids.len(), total);
                    }
                    let victory = g.b.victory().expect("合法兜底应收敛至终局");
                    assert_eq!(victory.winner_ids.len(), 1);
                    assert_eq!(g.b.living().count(), 1);
                    assert!(
                        g.b.seats
                            .iter()
                            .all(|s| g.b.fallback(&s.info.actor_id).is_none())
                    );
                }
            }
        }
    }
}

#[test]
fn public_negotiation_keeps_the_decision_with_the_same_player() {
    let mut g = Game::classic();
    let state = g.state();
    let offer = g
        .view(&viewer("p1", ViewerAccess::Player))
        .allowed_actions
        .into_iter()
        .find(|a| a.action_type == "speak")
        .unwrap();
    assert_eq!(offer.payload_schema["x-channel"], "turn");
    assert!(!g.is_legal("p2", "speak", json!({"content":"我还没接麦。"})));
    for bad in [
        json!({"content":" "}),
        json!({"content":"甲".repeat(401)}),
        json!({"content":g.b.seats[0].hand[0].id}),
        json!({"content":"公爵","card_id":"influence-01"}),
    ] {
        assert!(!g.is_legal("p1", "speak", bad));
    }
    let message = json!({"content":"我声称自己是公爵。"});
    let out = CoupReformation
        .apply_action(
            ApplyActionInput {
                state: state.clone(),
                actor_id: "p1".into(),
                action: action("speak", message.clone()),
            },
            &mut g.rng,
        )
        .unwrap();
    assert!(out.reenter_phase);
    assert_eq!(out.state.phase, state.phase);
    assert_eq!(out.events.len(), 1);
    assert_eq!(out.events[0].visibility, VisibilityScope::Public);
    assert_eq!(out.events[0].payload, message);
    g.b = Board::decode(out.state.data).unwrap();
    assert!(!g.is_legal("p1", "speak", message.clone()));
    assert_eq!(g.b.fallback("p1").unwrap().action_type, "income");
    g.act("tax", json!({}));
    assert!(g.is_legal("p2", "speak", message));
}

#[test]
fn empty_coin_spaces_stay_empty_when_money_moves_through_the_reserve() {
    let mut g = Game::setup(2, true, Duke, Inquisitor, 17);
    let stacks = |g: &Game| {
        let view = g.view(&viewer("观众", ViewerAccess::Spectator));
        let (seats, zones) = table_scene(&view);
        let reserve = zones.iter().find(|z| z.id == "reserve").unwrap();
        let amount = |stack: &Option<Vec<TableToken>>| {
            stack.as_ref().map(|tokens| {
                assert_eq!(tokens.len(), 1);
                tokens[0].count.unwrap()
            })
        };
        [
            amount(&seats[0].tokens),
            amount(&seats[1].tokens),
            amount(&reserve.tokens),
        ]
    };
    assert_eq!(stacks(&g), [Some(1), Some(2), None]);
    g.act("convert_self", json!({}));
    assert_eq!(stacks(&g), [None, Some(2), Some(1)]);
    g.act("embezzle", json!({}));
    assert_eq!(stacks(&g), [None, Some(3), None]);
}

#[test]
fn declared_role_receipts_are_visible_once_and_rolled_back_to_the_right_source() {
    for (deed, finance, advance) in [
        ("tax", Duke, 3),
        ("patronage", Bureaucrat, 3),
        ("speculate", Speculator, 5),
        ("embezzle", Duke, 4),
    ] {
        let mut g = Game::setup(3, true, finance, Inquisitor, 21);
        g.b.seats[0].coins = 8;
        g.b.reserve = 4;
        g.act(deed, json!({}));
        let public = g
            .view(&viewer("audience", ViewerAccess::Spectator))
            .public_state;
        assert_eq!(public["seats"][0]["coins"], 8 + advance);
        assert_eq!(
            public["treasury_reserve"],
            if deed == "embezzle" { 0 } else { 4 }
        );
        // 从响应窗口的检查点恢复，不能重复入账，也不能遗漏退还储备金。
        g.b = Board::decode(g.b.encode().unwrap()).unwrap();
        g.act("challenge", json!({}));
        g.act("concede", json!({}));
        g.first_card("lose");
        assert_eq!(g.b.reserve, 4);
        if deed == "speculate" {
            assert_eq!((g.b.seats[0].coins, g.b.seats[1].coins), (0, 10));
        } else {
            assert_eq!((g.b.seats[0].coins, g.b.seats[1].coins), (8, 2));
        }
    }
}

fn find_table_scene(node: &LayoutNode) -> Option<(&[TableSeat], &[TableZone])> {
    match node {
        LayoutNode::Item {
            content: StageComponent::TableScene { seats, zones, .. },
            ..
        } => Some((seats, zones)),
        LayoutNode::Row { children, .. } | LayoutNode::Column { children, .. } => {
            children.iter().find_map(find_table_scene)
        }
        LayoutNode::Item { .. } => None,
    }
}

fn table_scene(view: &ProjectedView) -> (&[TableSeat], &[TableZone]) {
    view.ui_directives
        .iter()
        .find_map(|directive| match directive {
            UiDirective::Layout { root } => find_table_scene(root),
            _ => None,
        })
        .expect("视图应包含布局树中的牌桌")
}

fn assert_non_empty_layout(node: &LayoutNode) {
    match node {
        LayoutNode::Row { children, .. } | LayoutNode::Column { children, .. } => {
            assert!(!children.is_empty(), "布局容器不得为空");
            for child in children {
                assert_non_empty_layout(child);
            }
        }
        LayoutNode::Item { .. } => {}
    }
}

fn assert_schema_1_3_layout(view: &ProjectedView) {
    let layouts: Vec<_> = view
        .ui_directives
        .iter()
        .filter_map(|directive| match directive {
            UiDirective::Layout { root } => Some(root),
            _ => None,
        })
        .collect();
    assert_eq!(layouts.len(), 1, "每份投影应只包含一棵布局树");
    assert_non_empty_layout(layouts[0]);
    let raw = serde_json::to_string(&view.ui_directives).expect("序列化指令");
    assert!(!raw.contains("target_selector"), "不得再下发 target_selector");
    assert!(!raw.contains("center_note"), "不得再下发 center_note");
}

#[test]
fn schema_1_3_layout_and_target_schemas_cover_phases_and_viewers() {
    // 1. 改革开局选阵营阶段：choice 使用带中文标题的 oneOf，根指令为 Layout。
    let mut g = Game::room(4, 33, json!({"mode": "reformation", "starter": 1}));
    let alleg_view = g.view(&viewer("p1", ViewerAccess::Player));
    assert_schema_1_3_layout(&alleg_view);
    let alleg = alleg_view
        .allowed_actions
        .iter()
        .find(|a| a.action_type == "allegiance")
        .unwrap();
    assert_eq!(
        alleg.payload_schema["properties"]["choice"]["oneOf"],
        json!([
            {"const": "loyalist", "title": "效忠派"},
            {"const": "reformist", "title": "改革派"}
        ])
    );

    // 2. 改革回合阶段：目标选择按阵营与规则动态生成 oneOf（含 display_name）。
    g.pick("allegiance", "loyalist");
    g.b.seats[0].coins = 8;
    let turn_view = g.view(&viewer("p1", ViewerAccess::Player));
    assert_schema_1_3_layout(&turn_view);
    let coup = turn_view
        .allowed_actions
        .iter()
        .find(|a| a.action_type == "coup")
        .unwrap();
    assert_eq!(
        coup.payload_schema["properties"]["target_id"]["oneOf"],
        json!([
            {"const": "p2", "title": "2 号"},
            {"const": "p4", "title": "4 号"}
        ])
    );
    let inspect = turn_view
        .allowed_actions
        .iter()
        .find(|a| a.action_type == "inspect")
        .unwrap();
    assert_eq!(
        inspect.payload_schema["properties"]["target_id"]["oneOf"],
        json!([
            {"const": "p2", "title": "2 号"},
            {"const": "p3", "title": "3 号"},
            {"const": "p4", "title": "4 号"}
        ])
    );
    assert!(
        turn_view
            .public_state["summary"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );

    // 3. 阻止阶段：block 的 choice 带角色中文标题；观众与特权复盘均符合布局树契约。
    g.act("aid", json!({}));
    let block_view = g.view(&viewer("p2", ViewerAccess::Player));
    assert_schema_1_3_layout(&block_view);
    let block = block_view
        .allowed_actions
        .iter()
        .find(|a| a.action_type == "block")
        .unwrap();
    assert_eq!(
        block.payload_schema["properties"]["choice"]["oneOf"],
        json!([{"const": "duke", "title": "公爵"}])
    );

    for (id, access, has_drawer) in [
        ("p3", ViewerAccess::Player, true),
        ("guest", ViewerAccess::Spectator, false),
        ("replay", ViewerAccess::AuthorizedReplay, true),
    ] {
        let v = g.view(&viewer(id, access));
        assert_schema_1_3_layout(&v);
        assert_eq!(
            v.ui_directives
                .iter()
                .any(|d| matches!(d, UiDirective::SecretDrawer { .. })),
            has_drawer
        );
    }

    // 4. 终局视图保持有效布局树与公开摘要。
    let mut end = Game::setup(2, false, Duke, Ambassador, 45);
    let lost = end.b.seats[1].hand.pop().unwrap();
    end.b.seats[1].lost.push(lost);
    end.b.seats[0].coins = 7;
    end.target("coup", "p2");
    end.first_card("lose");
    assert_eq!(end.b.stage, Stage::Over);
    for v in [
        end.view(&viewer("p1", ViewerAccess::Player)),
        end.view(&viewer("guest", ViewerAccess::Spectator)),
    ] {
        assert_schema_1_3_layout(&v);
        assert!(v.allowed_actions.is_empty());
        assert!(v.public_state["summary"].as_str().unwrap().contains("1 号"));
    }
}
