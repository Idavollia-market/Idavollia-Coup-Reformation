//! 法庭、席位与回合状态。保存待完成的响应，使断线恢复和复盘能从同一步继续。

use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use plugin_sdk::{abi::*, PluginRng};
use serde::{Serialize, Deserialize};
use serde_json::{json, Value};
use crate::cards::{Card, Deed, Role};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Seat {
    pub info: PlayerSeatView,
    pub coins: u32,
    pub reformist: bool,
    pub hand: Vec<Card>,
    pub lost: Vec<Card>,
    pub last_inspection: Option<Inspection>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Inspection { pub target: usize, pub role: Role, pub turn: u32 }

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Declaration { pub deed: Deed, pub target: Option<usize>, #[serde(default)] pub advance: u32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Claim { Action, Block { by: usize, role: Role } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Resume { End, OfferBlock, BlockHolds, BlockFails { by: usize } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Stage {
    Mode, Finance, Envoy, Starter, Allegiance, Deal, Draft { by: usize }, Turn,
    Challenge { claim: Claim, by: usize }, Block { by: usize }, Prove { claim: Claim, challenger: usize },
    Loss { by: usize, next: Resume },
    ReturnCourt { left: usize, recipient: Option<usize> }, GiveBack { to: usize },
    ShowInspector { by: usize }, InspectDecision, LendJester { by: usize }, Gift, Over,
}
impl Stage {
    pub(crate) fn key(self) -> &'static str {
        match self { Self::Mode=>"mode",Self::Finance=>"finance",Self::Envoy=>"envoy",Self::Starter=>"starter",Self::Allegiance=>"allegiance",Self::Deal=>"deal",Self::Draft{..}=>"draft",Self::Turn=>"turn",Self::Challenge{..}=>"challenge",Self::Block{..}=>"block",Self::Prove{..}=>"prove",Self::Loss{..}=>"loss",Self::ReturnCourt{..}=>"exchange",Self::GiveBack{..}=>"give_back",Self::ShowInspector{..}=>"show_inspector",Self::InspectDecision=>"inspect_decision",Self::LendJester{..}=>"lend_jester",Self::Gift=>"gift",Self::Over=>"over" }
    }
    pub(crate) fn before_play(self) -> bool { matches!(self,Self::Mode|Self::Finance|Self::Envoy|Self::Starter|Self::Allegiance|Self::Deal|Self::Draft{..}) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Board {
    pub room: String,
    pub seats: Vec<Seat>,
    pub stage: Stage,
    pub turn: usize,
    pub turn_no: u32,
    pub reform: bool,
    pub finance: Role,
    pub envoy: Role,
    pub reserve: u32,
    pub deck: Vec<Card>,
    pub pending: Option<Declaration>,
    // 仅裁判记录被检视的是哪张实体牌；判官只得到角色，不取得实体编号。
    pub inspected_card: Option<String>,
    pub last: String,
    #[serde(default)]
    pub alt_art: BTreeMap<Role, u8>,
    #[serde(default)]
    pub spoken: bool,
}

impl Board {
    pub(crate) fn new(room: String, players: Vec<RoomPlayer>) -> Self {
        let seats = players.into_iter().map(|p| Seat {
            info: PlayerSeatView { actor_id:p.id, seat_no:p.seat_no, display_name:p.display_name },
            coins:0, reformist:false, hand:vec![], lost:vec![], last_inspection:None,
        }).collect();
        Self {room,seats,stage:Stage::Mode,turn:0,turn_no:1,reform:false,finance:Role::Duke,envoy:Role::Ambassador,reserve:0,deck:vec![],pending:None,inspected_card:None,last:"开局前选择法庭规则。".into(),alt_art:BTreeMap::new(),spoken:false}
    }
    pub(crate) fn face(&self, role: Role) -> String {
        match self.alt_art.get(&role) {
            Some(v) => format!("{}_alt_{v}", role.key()),
            None => role.key().into(),
        }
    }
    pub(crate) fn decode(data: Value) -> Result<Self, AbiError> { serde_json::from_value(data).map_err(|_| AbiError::new("invalid_state","无法读取政变对局")) }
    pub(crate) fn encode(&self) -> Result<Value, AbiError> { serde_json::to_value(self).map_err(|_| AbiError::new("invalid_state","无法保存政变对局")) }
    pub(crate) fn id(&self, i:usize) -> &str { &self.seats[i].info.actor_id }
    pub(crate) fn name(&self, i:usize) -> &str { &self.seats[i].info.display_name }
    pub(crate) fn index(&self,id:&str) -> Option<usize> { self.seats.iter().position(|s| s.info.actor_id==id) }
    pub(crate) fn alive(&self,i:usize) -> bool { self.seats[i].lost.len()<2 }
    pub(crate) fn living(&self) -> impl Iterator<Item=usize> + '_ { (0..self.seats.len()).filter(|&i|self.alive(i)) }
    pub(crate) fn clockwise(&self, from:usize) -> impl Iterator<Item=usize> + '_ { (1..self.seats.len()).map(move |offset|(from+offset)%self.seats.len()) }
    pub(crate) fn rivals(&self, a:usize, b:usize) -> bool {
        !self.reform || self.seats[a].reformist!=self.seats[b].reformist || self.living().all(|i|self.seats[i].reformist==self.seats[a].reformist)
    }
    pub(crate) fn roles(&self) -> [Role;5] { [self.finance,Role::Captain,Role::Assassin,Role::Contessa,self.envoy] }
    pub(crate) fn declaration(&self) -> Declaration { self.pending.expect("响应阶段必须保留原行动") }
    pub(crate) fn claimant(&self,claim:Claim) -> usize { match claim {Claim::Action=>self.turn,Claim::Block{by,..}=>by} }
    pub(crate) fn claim_role(&self,claim:Claim) -> Role { match claim {Claim::Action=>self.declaration().deed.role(self.envoy,self.finance).expect("宣称对应角色"),Claim::Block{role,..}=>role} }
    pub(crate) fn negative(&self,claim:Claim) -> bool { claim==Claim::Action && self.declaration().deed==Deed::Embezzle }
    pub(crate) fn active(&self) -> Option<usize> {
        Some(match self.stage {
            Stage::Challenge{by,..}|Stage::Block{by}|Stage::Loss{by,..}|Stage::ShowInspector{by}|Stage::LendJester{by}|Stage::Draft{by}=>by,
            Stage::Prove{claim,..}=>self.claimant(claim),Stage::Over=>return None,_=>self.turn,
        })
    }
    pub(crate) fn phase(&self) -> Phase { Phase { name:self.stage.key().into(),round_num:self.turn_no,floor_mode:FloorMode::Sequential,active_speaker_id:self.active().map(|i|self.id(i).into()) } }
    pub(crate) fn victory(&self) -> Option<VictoryResult> {
        if self.stage!=Stage::Over {return None}
        let winner=self.living().next()?;
        Some(VictoryResult{winning_teams:vec![],winner_ids:vec![self.id(winner).into()],reason:"last_influence".into(),summary:format!("{} 是唯一仍有势力的玩家，赢得政变。",self.name(winner))})
    }
    pub(crate) fn public_event(&self,kind:&str,by:usize,mut payload:Value,summary:String)->NewEvent{
        payload["summary"]=json!(summary);
        NewEvent { event_type:kind.into(),actor_id:Some(self.id(by).into()),payload,visibility:VisibilityScope::Public }
    }
    pub(crate) fn personal(&self,kind:&str,by:usize,payload:Value)->NewEvent {
        NewEvent{event_type:kind.into(),actor_id:Some(self.id(by).into()),payload,visibility:VisibilityScope::Players{targets:vec![self.id(by).into()]}}
    }
    pub(crate) fn receive(&mut self, who:usize, card:Card, events:&mut Vec<NewEvent>) {
        events.push(self.personal("influence_received",who,json!({"card_id":card.id,"role":card.role.key()})));
        self.seats[who].hand.push(card);
    }
    pub(crate) fn draw(&mut self,who:usize,events:&mut Vec<NewEvent>){
        let card=self.deck.pop().expect("开局配牌保证法庭可抽");self.receive(who,card,events);
    }
    pub(crate) fn remove_card(&mut self,who:usize,id:&str)->Card{
        let pos=self.seats[who].hand.iter().position(|c| c.id==id).expect("已验证手牌归属");
        self.seats[who].hand.remove(pos)
    }
    pub(crate) fn deal(&mut self, draft:bool, rng:&mut impl PluginRng, events:&mut Vec<NewEvent>) {
        let n=self.seats.len();
        let copies=match n {2..=6=>3,7..=8=>4,_=>5};
        let mut roles=self.roles().repeat(copies);
        // 先随机配对角色与实体号，再独立洗牌；知悉手牌号不能反推出角色或牌库位置。
        rng.shuffle(&mut roles);
        self.deck=roles.into_iter().enumerate().map(|(i,role)|Card{id:format!("influence-{:02}",i+1),role}).collect();
        rng.shuffle(&mut self.deck);
        for seat in &mut self.seats {seat.coins=2}
        if n==2 {self.seats[self.turn].coins=1}
        if draft {
            for who in 0..2 {
                for role in self.roles() {
                    let pos=self.deck.iter().position(|c|c.role==role).expect("双人三组各有一张同角色牌");
                    let card=self.deck.remove(pos);self.receive(who,card,events);
                }
            }
            self.stage=Stage::Draft{by:self.turn};
        } else {
            for _ in 0..2 {for who in 0..n {self.draw(who,events)}}
            self.stage=Stage::Turn;
        }
        events.push(self.public_event("dealt",self.turn,json!({"draft":draft}),if draft {"双人轮选：各从五种角色中秘密保留一张。".into()} else {format!("发牌完毕，{} 先手。",self.name(self.turn))}));
    }
    pub(crate) fn finish_turn(&mut self,events:&mut Vec<NewEvent>){
        self.pending=None;
        self.inspected_card=None;
        for i in 0..self.seats.len() {if !self.alive(i) {self.seats[i].coins=0}}
        if self.living().count()==1 {
            self.stage=Stage::Over;
            let winner=self.living().next().expect("有唯一胜者");
            events.push(self.public_event("victory",winner,json!({}),self.victory().unwrap().summary));
        } else {
            let next=self.clockwise(self.turn).find(|&i|self.alive(i)).expect("至少另有一名玩家");self.turn=next;
            self.turn_no+=1; self.stage=Stage::Turn;
        }
    }
}
