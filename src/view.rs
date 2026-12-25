//! 视角投影与标准牌桌。公开翻牌使用席位槽位，检视、轮选及交换候选只发给获准席位。

use alloc::{format, string::String, vec, vec::Vec};
use plugin_sdk::abi::*;
use serde_json::{json,Value};
use crate::{cards::{Deed,Role},options::Offer,state::{Board,Claim,Resume,Stage}};

fn card(asset:&str,label:&str)->TableCard {
    TableCard{asset_id:asset.into(),alt:label.into(),instance_id:None,caption:None,detail:None,detail_placement:None,face_down:false,value: None}
}
fn zone(id:&str,slot:TableSlot,label:&str,cards:Vec<TableCard>)->TableZone{
    TableZone{id:id.into(),slot,label:label.into(),cards,tokens:None,count:None}
}
pub(crate) fn choice_label(value:&str)->&str{
    match value {
        "loyalist" => "效忠派",
        "reformist" => "改革派",
        _ => match Role::from_key(value) { Some(role) => role.name(), None => value },
    }
}

impl Board {
    // 牌桌标题和公开事件共用同一句宣告。角色仅取自行动规则或公开的阻止选项。
    pub(crate) fn claim_text(&self, claim: Claim) -> String {
        let p = self.declaration();
        let actor = self.name(self.turn);
        if let Claim::Block { by, role } = claim {
            let action = match p.deed {
                Deed::Aid => "外资援助",
                Deed::Assassinate => "刺杀",
                Deed::Steal => "偷窃",
                Deed::Juggle => "骚乱",
                _ => p.deed.label(),
            };
            return format!("{} 声称以{}阻止 {actor} 的{action}", self.name(by), role.name());
        }
        let target = p.target.map_or("", |i| self.name(i));
        let action = match p.deed {
            Deed::Tax => String::from("征税 3 币"),
            Deed::Assassinate => format!("支付 3 币刺杀 {target}"),
            Deed::Steal => format!("向 {target} 偷取至多 2 币"),
            Deed::Exchange => String::from("交换角色牌"),
            Deed::Inspect => format!("检视 {target} 的一张牌"),
            Deed::Juggle => format!("对 {target} 发动骚乱"),
            Deed::Patronage => String::from("发动共赢"),
            Deed::Speculate => String::from("发动投机"),
            Deed::Embezzle => return format!("{actor} 声称没有{}，要挪用全部储备金", self.finance.name()),
            Deed::Coup => return format!("{actor} 支付 7 币对 {target} 发动政变"),
            Deed::ConvertOther => return format!("{actor} 支付 2 币转化 {target}"),
            Deed::Income | Deed::Aid | Deed::ConvertSelf => return format!("{actor} · {}", p.deed.label()),
        };
        format!("{actor} 声称是{}，要{action}", self.claim_role(claim).name())
    }
    pub(crate) fn challenge_text(&self, claim: Claim, challenger: usize) -> String {
        format!("{} 提出质疑 · {}", self.name(challenger), self.claim_text(claim))
    }
    fn instruction(&self)->String {
        let by=self.active().map_or("",|i|self.name(i));
        match self.stage{
            Stage::Allegiance=>format!("{by} 选择自己的阵营，其余席位顺时针交替。"),
            Stage::Draft{..}=>format!("{by} 从五个角色中秘密保留一个。"),
            Stage::Turn if self.seats[self.turn].coins>=10=>format!("{by} 有至少 10 币，本回合必须政变。"),
            Stage::Turn=>format!("轮到 {by} 行动。角色行动允许虚张声势。"),
            Stage::Challenge{claim,..}=>format!("{}。{by} 可以质疑或放行。",self.claim_text(claim)),
            Stage::Block{..}=>format!("{by} 可以阻止此次行动，或放行。"),
            Stage::Prove{claim,challenger}=>format!("{}。{} 提出质疑，等待 {by} 自证或认败。",self.claim_text(claim),self.name(challenger)),
            Stage::Loss { by: seat, next } => {
                let remaining = self.seats[seat].hand.len().saturating_sub(1);
                let mut text = format!("{by} 选择一张势力牌公开翻面。");
                if remaining == 0 {
                    text.push_str("这是最后一张，翻开后将被流放。");
                } else {
                    text.push_str(&format!("翻开后剩 {remaining} 点势力。"));
                }
                if self.declaration().deed == Deed::Assassinate {
                    match next {
                        Resume::BlockFails { .. } if remaining > 0 =>
                            text.push_str("阻止被揭穿，随后刺杀仍会生效，须再翻一张。"),
                        Resume::End if seat == self.turn =>
                            text.push_str("刺杀取消，已退回 3 币。"),
                        Resume::End => text.push_str("刺杀已付 3 币，不重复扣费。"),
                        Resume::BlockHolds => text.push_str("阻止成立，刺杀费不退。"),
                        _ => {}
                    }
                }
                text
            }
            Stage::ReturnCourt{left,..}=>format!("{by} 还需选择 {left} 张牌洗回法庭。"),
            Stage::GiveBack{to}=>format!("{by} 选择一张牌暗交给 {}。",self.name(to)),
            Stage::ShowInspector{..}=>format!("{by} 选择一张牌，仅向判官展示。"),
            Stage::InspectDecision=>format!("{by} 在暗屉中查看角色，决定交还或强制更换。"),
            Stage::LendJester{..}=>format!("{by} 选择一张牌暗交给弄臣。"),
            Stage::Gift=>format!("{by} 选择一名其他存活玩家，交给其 1 币。"),
            Stage::Over=>format!("{}{}",self.ruling,self.victory().unwrap().summary),
        }
    }
    fn intention(&self)->Option<String>{
        self.pending.map(|p|match p.target{Some(j)=>format!("{} → {} · {}",self.name(self.turn),self.name(j),p.deed.label()),None=>format!("{} · {}",self.name(self.turn),p.deed.label())})
    }
    // 有行动者时客户端优先显示点选提示，判定放在阶段标题中，保留原有操作提示。
    fn phase_label(&self) -> Option<String> {
        let result = self.ruling.trim_end_matches('。');
        match self.stage {
            Stage::Challenge { claim, .. } => Some(format!("质疑窗口 · {}", self.claim_text(claim))),
            Stage::Prove { claim, challenger } => Some(self.challenge_text(claim, challenger)),
            Stage::Block { .. } if result.is_empty() => Some(format!("阻止窗口 · {}", self.claim_text(Claim::Action))),
            Stage::Loss { .. } if result.is_empty() => self.intention().map(|p| format!("选择失势牌 · {p}")),
            _ if result.is_empty() => None,
            Stage::Loss { .. } => Some(format!("选择失势牌 · {result}")),
            Stage::Block { .. } => Some(format!("阻止窗口 · {result}")),
            Stage::Turn => Some(format!("行动回合 · 上轮{result}")),
            _ => None,
        }
    }
    fn public(&self)->Value{
        let seats:Vec<_>=self.seats.iter().enumerate().map(|(i,s)| {
            let mut seat = json!({"actor_id":self.id(i),"coins":s.coins,
            "influence":if self.stage.before_play(){Value::Null}else{json!(2-s.lost.len())},
            "allegiance":self.faction(i),"revealed":s.lost.iter().map(|c|c.role).collect::<Vec<_>>() });
            seat.as_object_mut().unwrap().retain(|_, value| !value.is_null() && !value.as_array().is_some_and(|a| a.is_empty()));
            seat
        }).collect();
        let mut data = json!({"seats":seats,"court_count":self.deck.len(),"reformation":self.reform,"treasury_reserve":self.reserve,
            "court_roles":self.roles(),"alive_ids":self.living().map(|i|self.id(i)).collect::<Vec<_>>(),
            "turn_owner":self.id(self.turn),"summary":self.instruction(),"phase_label":self.phase_label(),"declaration":self.intention(),"last_result":self.last,"victory":self.victory()});
        data.as_object_mut().unwrap().retain(|_, value| !value.is_null() && value != "");
        data
    }
    fn faction(&self,i:usize)->Option<&'static str>{
        if !self.reform || matches!(self.stage,Stage::Allegiance){return None}
        Some(if self.seats[i].reformist{"reformist"}else{"loyalist"})
    }
    fn my_seat(&self,v:&ViewerContext)->Option<usize>{if v.access==ViewerAccess::Player{self.index(&v.viewer_id)}else{None}}
    fn privileged(v:&ViewerContext)->bool{matches!(v.access,ViewerAccess::GameMaster|ViewerAccess::AuthorizedReplay|ViewerAccess::AuthorizedSpectator)}
    fn seat_private(&self,i:usize)->Value{
        let s=&self.seats[i];
        // 牌库角色是公开词表，私有信息是各实体牌与本局角色的对应关系。
        let court = self.roles();
        let role_index = |role: Role| court.iter().position(|&r| r == role)
            .expect("发牌和检视的角色都来自本局法庭");
        let hand: Vec<_> = s.hand.iter().map(|c| json!({
            "card_id": c.id, "role_index": role_index(c.role)
        })).collect();
        let seen=s.last_inspection.as_ref().map(|p|json!({
            "target_id":self.id(p.target),"turn":p.turn,"role_index":role_index(p.role)
        }));
        let mut data = json!({"hand":hand,"last_inspection":seen});
        data.as_object_mut().unwrap().retain(|key, value| {
            !value.is_null()
                && !(matches!(key.as_str(), "hand") && value.as_array().is_some_and(|a| a.is_empty()))
        });
        data
    }
    fn private(&self,v:&ViewerContext)->Value{
        if let Some(i)=self.my_seat(v){return self.seat_private(i)}
        if Self::privileged(v){let all:Vec<_>=(0..self.seats.len()).map(|i|json!({"actor_id":self.id(i),"private":self.seat_private(i)})).collect();return json!({"players":all})}
        json!({})
    }
    fn secrets(&self,i:usize)->Vec<SecretEntry>{
        let mut entries:Vec<_>=self.seats[i].hand.iter().map(|c|SecretEntry{label:format!("{} · 手牌",self.name(i)),content:c.role.name().into(),asset_id:Some(self.face(c.role))}).collect();
        if let Some(p)=&self.seats[i].last_inspection {entries.push(SecretEntry{label:format!("第 {} 回合 · 检视 {}",p.turn,self.name(p.target)),content:format!("当时展示的是{}。",p.role.name()),asset_id:Some(self.face(p.role))})}
        entries
    }
    fn scene(&self,mine:Option<usize>,offers:&[Offer])->UiDirective{
        let seats=self.seats.iter().enumerate().map(|(i,s)|{
            let shown=s.lost.iter().enumerate().map(|(j,c)|{let mut face=card(&self.face(c.role),c.role.name());face.instance_id=Some(format!("lost:{}:{j}",self.id(i)));face}).collect();
            let mut badges=vec![];
            if let Some(f)=self.faction(i) {badges.push(TableBadge{label:choice_label(f).into(),tone:if s.reformist{BadgeTone::Success}else{BadgeTone::Neutral}})}
            let concealed=if self.stage.before_play()||Some(i)==mine{0}else{(2-s.lost.len()) as u32};
            TableSeat{actor_id:self.id(i).into(),status:if self.stage.before_play(){String::new()}else if self.alive(i){format!("势力 {}",2-s.lost.len())}else{"已流放".into()},
                badges,dimmed:!self.alive(i),concealed,shown,back_asset:(concealed>0).then(||"back".into()),token_asset:None,
                tokens:if self.stage.before_play()||s.coins==0{None}else{Some(vec![TableToken{instance_id:Some(format!("coins:{}",self.id(i))),asset_id:"coin".into(),label:"钱币".into(),count:Some(s.coins)}])}}
        }).collect();
        let mut zones=vec![];
        if !self.stage.before_play(){
            let mut back=card("back","法庭牌库");back.face_down=true;
            let mut pile=zone("court",TableSlot::Pile,"法庭",vec![back]);pile.count=Some(self.deck.len() as u32);zones.push(pile);
            if self.reform{
                let mut reserve=zone("reserve",TableSlot::Center,"国库储备金",vec![card("reserve","国库储备金")]);
                reserve.tokens=(self.reserve>0).then(||vec![TableToken{instance_id:Some("reserve:coins".into()),asset_id:"coin".into(),label:"储备金".into(),count:Some(self.reserve)}]);zones.push(reserve);
            }
        }
        if let Some(i)=mine {
            let hand:Vec<_>=self.seats[i].hand.iter().map(|c|{
                let mut face=card(&self.face(c.role),c.role.name());face.instance_id=Some(c.id.clone());
                face
            }).collect();
            if !hand.is_empty(){zones.push(zone("hand",TableSlot::Hand,offers.iter().find(|o|o.field==Some("card_id")).map_or("你的势力牌",|o|o.label),hand))}
        }
        let mut actions = Vec::new();
        for o in offers.iter().filter(|o|o.field==Some("card_id")) {
            actions.push(TableAction::new(o.key,vec![TableBinding::cards("hand","card_id")]));
        }
        for o in offers.iter().filter(|o|o.field==Some("choice")){
            let choices=o.values.iter().map(|s|{let label=choice_label(s);let asset=Role::from_key(s).map_or_else(||String::from(s.as_str()),|r|self.face(r));let mut c=card(&asset,label);c.caption=Some(label.into());c.value=Some(json!(s));c}).collect();
            actions.push(TableAction::new(o.key,vec![TableBinding::choices(o.key,"choice")]));
            zones.push(zone(o.key,TableSlot::Choices,o.label,choices));
        }
        layout(item(StageComponent::TableScene { seats, zones, actions }))
    }
    pub(crate) fn project(&self, v: &ViewerContext) -> ProjectedView {
        let mine = self.my_seat(v);
        let offers = mine.map(|i| self.offers(i)).unwrap_or_default();
        let mut ui = vec![self.scene(mine, &offers)];
        if let Some(i) = mine {
            ui.push(UiDirective::SecretDrawer {
                entries: self.secrets(i),
                press_to_reveal: true,
            });
        } else if Self::privileged(v) {
            ui.push(UiDirective::SecretDrawer {
                entries: (0..self.seats.len())
                    .flat_map(|i| self.secrets(i))
                    .collect(),
                press_to_reveal: false,
            });
        }
        ProjectedView {
            room_id: self.room.clone(),
            viewer_id: v.viewer_id.clone(),
            phase: self.stage.key().into(),
            phase_seq: 0,
            round_num: self.turn_no,
            floor_mode: FloorMode::Sequential,
            active_speaker_id: self.active().map(|i| self.id(i).into()),
            players: self.seats.iter().map(|s| s.info.clone()).collect(),
            public_state: self.public(),
            private_state: self.private(v),
            allowed_actions: offers.iter().map(|o| o.allowed(self)).collect(),
            ui_directives: ui,
        }
    }
}
