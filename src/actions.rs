//! 行动与响应结算。宣称、质疑、阻止和失势各自等待应行动的玩家。

use alloc::{format, vec, vec::Vec};
use plugin_sdk::{PluginRng,abi::*};
use serde_json::json;
use crate::{cards::{Deed,Role},state::{Board,Claim,Declaration,Inspection,Resume,Stage}};

impl Board {
    /// 调用方已按同一份候选表校验载荷。每个提交只推进一次权威状态。
    pub(crate) fn apply(&mut self, action:&GameAction,rng:&mut impl PluginRng,ev:&mut Vec<NewEvent>){
        let actor=self.active().expect("终局拒绝提交");
        let key=action.action_type.as_str();
        if key=="speak" {
            self.spoken=true;
            let content=action.payload["content"].as_str().unwrap_or("").trim();
            ev.push(NewEvent{event_type:"player_spoke".into(),actor_id:Some(self.id(actor).into()),payload:json!({"content":content}),visibility:VisibilityScope::Public});
            return;
        }
        self.spoken=false;
        let pick=action.payload["choice"].as_str().unwrap_or("");
        let card_id=action.payload["card_id"].as_str().unwrap_or("");
        let target=action.payload["target_id"].as_str().and_then(|id|self.index(id));
        match self.stage {
            Stage::Mode if key=="toggle_artwork"=>{
                if self.alt_art.is_empty() {
                    for (r,n) in Role::ALTERNATES {
                        let v=1+rng.gen_range_usize(0..usize::from(n)) as u8;
                        self.alt_art.insert(r,v);
                    }
                    ev.push(self.public_event("artwork_toggled",actor,json!({"alternate":true}),"已切换为替换卡面。".into()));
                } else {
                    self.alt_art.clear();
                    ev.push(self.public_event("artwork_toggled",actor,json!({"alternate":false}),"已恢复默认卡面。".into()));
                }
            }
            Stage::Mode=>{
                self.reform=matches!(pick,"reformation"|"custom_reform");
                self.envoy=if self.reform{Role::Inquisitor}else{Role::Ambassador};
                self.stage=if pick.starts_with("custom"){Stage::Finance}else{Stage::Starter};
                ev.push(self.public_event("mode_chosen",actor,json!({"mode":pick}),if self.reform{"启用改革阵营与国库储备金。".into()}else{"使用无阵营法庭。".into()}));
            }
            Stage::Finance=>{self.finance=Role::from_key(pick).unwrap(); self.stage=Stage::Envoy;}
            Stage::Envoy=>{self.envoy=Role::from_key(pick).unwrap(); self.stage=Stage::Starter;}
            Stage::Starter=>{
                self.turn=target.unwrap();
                if self.reform {self.stage=Stage::Allegiance} else {self.prepare_deal(rng,ev)}
            }
            Stage::Allegiance=>{
                let n=self.seats.len();
                for i in 0..n {self.seats[(self.turn+i)%n].reformist=(pick=="reformist") ^ (i%2==1)}
                self.prepare_deal(rng,ev);
            }
            Stage::Deal=>self.deal(pick=="draft_deal",rng,ev),
            Stage::Draft{by}=>{
                self.seats[by].hand.retain(|c|c.id==card_id);
                if by==self.turn {self.stage=Stage::Draft{by:1-by}} else {
                    self.draw(self.turn,ev);self.draw(1-self.turn,ev); self.stage=Stage::Turn;
                    ev.push(self.public_event("draft_done",by,json!({}),"双方各保留一张，并从第三组各抽一张。".into()));
                }
            }
            Stage::Turn=>{
                let deed=Deed::ALL.into_iter().find(|d|d.key()==key).unwrap();
                self.seats[actor].coins-=deed.cost();
                let advance=match deed {
                    Deed::Tax|Deed::Patronage=>3,
                    Deed::Speculate=>self.seats[actor].coins.min(5),
                    Deed::Embezzle=>core::mem::take(&mut self.reserve),
                    _=>0,
                };
                self.seats[actor].coins+=advance;
                self.pending=Some(Declaration{deed,target,advance});
                let dest=target.map(|i|format!("，目标为 {}",self.name(i))).unwrap_or_default();
                ev.push(self.public_event("declared",actor,json!({"action":deed.key(),"target_id":target.map(|i|self.id(i))}),format!("{} 发动{}{}。",self.name(actor),deed.label(),dest)));
                if deed.role(self.envoy,self.finance).is_some(){self.challenge_window(Claim::Action,actor,ev)}else{self.block_window(actor,ev)}
            }
            Stage::Challenge{claim,by}=>{
                if key=="pass" {self.challenge_window(claim,by,ev)} else {
                    self.stage=Stage::Prove{claim,challenger:by};
                    ev.push(self.public_event("challenged",by,json!({"claimant":self.id(self.claimant(claim))}),format!("{} 提出质疑。",self.name(by))));
                }
            }
            Stage::Block{by}=>{
                if key=="pass"{self.block_window(by,ev)}else{
                    let role=Role::from_key(pick).unwrap();
                    ev.push(self.public_event("block_claimed",by,json!({"role":role.key()}),format!("{} 声称以{}阻止行动。",self.name(by),role.name())));
                    self.challenge_window(Claim::Block{by,role},by,ev);
                }
            }
            Stage::Prove{claim,challenger}=>{
                if key=="concede" {self.concede(claim,challenger,ev)}
                else {self.prove(claim,challenger,card_id,rng,ev)}
            }
            Stage::Loss{by,next}=>{
                let card=self.remove_card(by,card_id);
                let slot=format!("lost:{}:{}",self.id(by),self.seats[by].lost.len());
                ev.push(self.personal("loss_origin",by,json!({"card_id":card.id})));
                ev.push(self.public_event("influence_lost",by,json!({"role":card.role.key(),"slot":slot}),format!("{} 翻开{}，失去一点势力。",self.name(by),card.role.name())));
                self.seats[by].lost.push(card);
                if !self.alive(by) {
                    ev.push(self.public_event("exiled",by,json!({}),format!("{} 已被流放。",self.name(by))));
                    // 基础书第六页：偷窃的目标若因假阻止失去末张牌，先结算这次偷窃，再把余币退还国库。
                    let p=self.declaration();
                    let steal_pending=p.deed==Deed::Steal && p.target==Some(by) && matches!(next,Resume::BlockFails{..}|Resume::OfferBlock);
                    if !steal_pending {self.seats[by].coins=0}
                }
                match next {
                    Resume::End=>self.finish_turn(ev),Resume::OfferBlock=>self.block_window(self.turn,ev),
                    Resume::BlockHolds=>self.block_holds(ev),Resume::BlockFails{by}=>self.block_window(by,ev),
                }
            }
            Stage::ReturnCourt{left,recipient}=>{
                let card=self.remove_card(actor,card_id);
                ev.push(self.personal("return_origin",actor,json!({"card_id":card.id})));
                ev.push(self.public_event("card_returned",actor,json!({}),format!("{} 将一张牌暗洗回法庭。",self.name(actor))));
                self.deck.push(card);
                if left>1 {self.stage=Stage::ReturnCourt{left:left-1,recipient}}else{
                    rng.shuffle(&mut self.deck);
                    if let Some(to)=recipient {self.stage=Stage::GiveBack{to}}else{self.finish_turn(ev)}
                }
            }
            Stage::LendJester{by}=>{
                let card=self.remove_card(by,card_id);
                ev.push(self.personal("card_lent_origin",by,json!({"card_id":card.id})));
                self.receive(self.turn,card,ev);
                self.stage=Stage::ReturnCourt{left:1,recipient:Some(by)};
                ev.push(self.public_event("card_lent",by,json!({"to":self.id(self.turn)}),format!("{} 向弄臣暗交了一张牌。",self.name(by))));
            }
            Stage::GiveBack{to}=>{
                let card=self.remove_card(actor,card_id);
                ev.push(self.personal("card_lent_origin",actor,json!({"card_id":card.id})));
                self.receive(to,card,ev);
                ev.push(self.public_event("card_lent",actor,json!({"to":self.id(to)}),format!("弄臣向 {} 暗交了一张牌。",self.name(to))));
                self.finish_turn(ev);
            }
            Stage::ShowInspector{by}=>{
                let card=self.seats[by].hand.iter().find(|c|c.id==card_id).unwrap();
                self.inspected_card=Some(card.id.clone());
                let role=card.role;
                self.seats[self.turn].last_inspection=Some(Inspection{target:by,role,turn:self.turn_no});
                ev.push(self.public_event("card_shown_privately",by,json!({"to":self.id(self.turn)}),format!("{} 仅向判官展示了一张牌。",self.name(by))));
                ev.push(self.personal("inspected",self.turn,json!({"target_id":self.id(by),"role":role.key()})));
                self.stage=Stage::InspectDecision;
            }
            Stage::InspectDecision=>{
                let by=self.declaration().target.unwrap();
                if key=="replace" {
                    let id=self.inspected_card.take().unwrap();
                    let old=self.remove_card(by,&id);
                    // 先抽新牌再洗回旧牌，目标不可能立刻抽回同一张实体。
                    self.draw(by,ev);self.deck.push(old);rng.shuffle(&mut self.deck);
                }
                ev.push(self.public_event("inspection_done",actor,json!({"target_id":self.id(by),"replace":key=="replace"}),if key=="replace"{"判官要求目标更换所示的牌。".into()}else{"判官将原牌交还。".into()}));
                self.finish_turn(ev);
            }
            Stage::Gift=>{
                let to=target.unwrap(); self.seats[actor].coins-=1;self.seats[to].coins+=1;
                ev.push(self.public_event("gift",actor,json!({"to":self.id(to)}),format!("{} 将 1 币交给 {}。",self.name(actor),self.name(to))));
                self.finish_turn(ev);
            }
            Stage::Over=>unreachable!("终局无动作"),
        }
        if let Some(summary)=ev.iter().rev().filter(|e|e.visibility==VisibilityScope::Public).find_map(|e|e.payload["summary"].as_str()) {self.last=summary.into()}
    }

    fn prepare_deal(&mut self,rng:&mut impl PluginRng,ev:&mut Vec<NewEvent>) {
        if self.seats.len()==2 {self.stage=Stage::Deal}else{self.deal(false,rng,ev)}
    }
    fn challenge_window(&mut self,claim:Claim,after:usize,ev:&mut Vec<NewEvent>){
        let owner=self.claimant(claim);
        let next=self.clockwise(after).take_while(|&i|i!=owner).find(|&i|self.alive(i));
        if let Some(by)=next {self.stage=Stage::Challenge{claim,by}} else {
            match claim{Claim::Action=>self.block_window(self.turn,ev),Claim::Block{..}=>self.block_holds(ev)}
        }
    }
    fn block_window(&mut self,after:usize,ev:&mut Vec<NewEvent>){
        let next=self.clockwise(after).take_while(|&i|i!=self.turn).find(|&i|self.alive(i) && !self.block_roles(i).is_empty());
        if let Some(by)=next {self.stage=Stage::Block{by}}else{self.resolve(ev)}
    }
    fn concede(&mut self,claim:Claim,challenger:usize,ev:&mut Vec<NewEvent>){
        let who=self.claimant(claim);
        let next=match claim{
            Claim::Action=>{
                let p=self.declaration();
                let d=p.deed;
                self.seats[who].coins-=p.advance;
                if d==Deed::Embezzle {self.reserve+=p.advance;}
                self.seats[who].coins+=d.cost();
                if d==Deed::Speculate {
                    let balance=self.seats[who].coins;self.seats[who].coins=0;self.seats[challenger].coins+=balance;
                }
                Resume::End
            }
            Claim::Block{by,..}=>Resume::BlockFails{by},
        };
        ev.push(self.public_event("challenge_won",challenger,json!({"loser":self.id(who)}),format!("{} 认败，{} 的质疑成立。",self.name(who),self.name(challenger))));
        self.stage=Stage::Loss{by:who,next};
    }
    fn prove(&mut self,claim:Claim,challenger:usize,card_id:&str,rng:&mut impl PluginRng,ev:&mut Vec<NewEvent>){
        let owner=self.claimant(claim);
        let cards=if self.negative(claim){core::mem::take(&mut self.seats[owner].hand)}else{vec![self.remove_card(owner,card_id)]};
        let n=cards.len();
        let roles:Vec<_>=cards.iter().map(|c|c.role).collect();
        let names:Vec<_>=roles.iter().map(|r|r.name()).collect();
        ev.push(self.public_event("claim_proved",owner,json!({"roles":roles,"challenger":self.id(challenger)}),format!("{} 展示{}自证，然后重新抽牌。",self.name(owner),names.join("、"))));
        self.deck.extend(cards);rng.shuffle(&mut self.deck);
        for _ in 0..n {self.draw(owner,ev)}
        self.stage=Stage::Loss{by:challenger,next:if claim==Claim::Action{Resume::OfferBlock}else{Resume::BlockHolds}};
    }
    fn block_holds(&mut self,ev:&mut Vec<NewEvent>){
        let d=self.declaration().deed;
        ev.push(self.public_event("blocked",self.turn,json!({"action":d.key()}),format!("{} 受到阻止。",d.label())));
        // 弄臣的阻止只保护目标的手牌，仍然与法庭交换一张。
        if d==Deed::Juggle && self.alive(self.turn) && self.living().count()>1 {self.start_juggle(None,ev)}else{self.finish_turn(ev)}
    }
    fn start_juggle(&mut self,from:Option<usize>,ev:&mut Vec<NewEvent>){
        self.draw(self.turn,ev);
        self.stage=match from {Some(by)=>Stage::LendJester{by},None=>Stage::ReturnCourt{left:1,recipient:None}};
    }
    fn resolve(&mut self,ev:&mut Vec<NewEvent>){
        use Deed::*;
        let p=self.declaration();let d=p.deed;let i=self.turn;
        let living_target=p.target.filter(|&j|self.alive(j));
        match d {
            Income|Aid=>{self.seats[i].coins+=if d==Income{1}else{2};}
            Tax|Embezzle|Speculate=>{}
            Coup|Assassinate=>{
                if let Some(by)=living_target{self.stage=Stage::Loss{by,next:Resume::End};return}
            }
            Steal=>{
                let j=p.target.unwrap();let take=self.seats[j].coins.min(2);
                self.seats[j].coins-=take;self.seats[i].coins+=take;
                ev.push(self.public_event("stolen",i,json!({"target_id":self.id(j),"amount":take}),format!("{} 从 {} 处取得 {take} 币。",self.name(i),self.name(j))));
            }
            Exchange if self.living().count()>1=>{
                let n=if self.envoy==Role::Ambassador{2}else{1};
                for _ in 0..n{self.draw(i,ev)}
                self.stage=Stage::ReturnCourt{left:n,recipient:None};return
            }
            Inspect=>{if let Some(by)=living_target {self.stage=Stage::ShowInspector{by};return}}
            ConvertSelf|ConvertOther=>{
                self.reserve+=d.cost();let j=p.target.unwrap_or(i);self.seats[j].reformist=!self.seats[j].reformist;
                ev.push(self.public_event("converted",i,json!({"target_id":self.id(j),"reformist":self.seats[j].reformist}),format!("{} 翻转了阵营牌。",self.name(j))));
            }
            Juggle if self.living().count()>1=>{self.start_juggle(living_target,ev);return}
            Patronage=>{if self.living().count()>1{self.stage=Stage::Gift;return}}
            Exchange|Juggle=>{}
        }
        self.finish_turn(ev);
    }
}
