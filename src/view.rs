//! 视角投影与标准牌桌。公开翻牌使用席位槽位，检视、轮选及交换候选只发给获准席位。

use alloc::{format, string::String, vec, vec::Vec};
use plugin_sdk::abi::*;
use serde_json::{json,Value};
use crate::{cards::{Card,Role},options::Offer,state::{Board,Claim,Stage}};

fn card(asset:&str,label:&str)->TableCard {
    TableCard{asset_id:asset.into(),alt:label.into(),instance_id:None,caption:None,detail:None,detail_placement:None,face_down:false,pick:None}
}
fn zone(id:&str,slot:TableSlot,label:&str,cards:Vec<TableCard>)->TableZone{
    TableZone{id:id.into(),slot,label:label.into(),cards,tokens:None,count:None,order_field:None,when_field:None,drops:None}
}
fn pick(offer:&Offer,value:&str)->TablePick{
    TablePick{action_type:offer.key.into(),field:offer.field.unwrap().into(),value:json!(value),requires:vec![],target_ids:vec![],primary:true,await_drop:None,hint:None,confirm:Some(true)}
}
fn choice_label(value:&str)->&str{
    match value {"classic"=>"经典 · 公爵与大使","reformation"=>"改革 · 阵营与判官","custom_classic"=>"自选角色 · 无阵营","custom_reform"=>"自选角色 · 改革阵营","loyalist"=>"效忠派","reformist"=>"改革派","random_deal"=>"随机发两张","draft_deal"=>"双人秘密轮选",_=>match Role::from_key(value){Some(r)=>r.name(),None=>value}}
}
fn private_cards(cards:&[Card])->Vec<Value>{ cards.iter().map(|c|json!({"card_id":c.id,"role":c.role.key()})).collect() }

impl Board {
    fn claim_text(&self,claim:Claim)->String {
        let name=self.name(self.claimant(claim));let role=self.claim_role(claim).name();
        match claim { Claim::Action if self.negative(claim)=>format!("{name} 声称自己没有{role}"),Claim::Action=>format!("{name} 声称自己有{role}"),Claim::Block{..}=>format!("{name} 声称以{role}阻止行动") }
    }
    fn instruction(&self)->String {
        let by=self.active().map_or("",|i|self.name(i));
        match self.stage{
            Stage::Mode=>"选择经典或改革；自选玩法可替换财政与外交角色。".into(),
            Stage::Finance=>"选择公爵，或以官僚、投机者替换公爵。".into(),
            Stage::Envoy=>"选择大使，或以判官、弄臣替换大使。".into(),
            Stage::Starter=>"指定起始玩家；连局可选上一局胜者。".into(),
            Stage::Allegiance=>format!("{by} 选择自己的阵营，其余席位顺时针交替。"),
            Stage::Deal=>"双人局先手 1 币，后手 2 币。请选择发牌方式。".into(),
            Stage::Draft{..}=>format!("{by} 从五个角色中秘密保留一个。"),
            Stage::Turn if self.seats[self.turn].coins>=10=>format!("{by} 有至少 10 币，本回合必须政变。"),
            Stage::Turn=>format!("轮到 {by} 行动。角色行动允许虚张声势。"),
            Stage::Challenge{claim,..}=>format!("{}。{by} 可以质疑或放行。",self.claim_text(claim)),
            Stage::Block{..}=>format!("{by} 可以阻止此次行动，或放行。"),
            Stage::Prove{claim,challenger}=>format!("{}。{} 提出质疑，等待 {by} 自证或认败。",self.claim_text(claim),self.name(challenger)),
            Stage::Loss{..}=>format!("{by} 选择一张势力牌公开翻面。"),
            Stage::ReturnCourt{left,..}=>format!("{by} 还需选择 {left} 张牌洗回法庭。"),
            Stage::GiveBack{to}=>format!("{by} 选择一张牌暗交给 {}。",self.name(to)),
            Stage::ShowInspector{..}=>format!("{by} 选择一张牌，仅向判官展示。"),
            Stage::InspectDecision=>format!("{by} 在暗屉中查看角色，决定交还或强制更换。"),
            Stage::LendJester{..}=>format!("{by} 选择一张牌暗交给弄臣。"),
            Stage::Gift=>format!("{by} 选择一名其他存活玩家，交给其 1 币。"),
            Stage::Over=>self.victory().unwrap().summary,
        }
    }
    fn intention(&self)->Option<String>{
        self.pending.map(|p|match p.target{Some(j)=>format!("{} → {} · {}",self.name(self.turn),self.name(j),p.deed.label()),None=>format!("{} · {}",self.name(self.turn),p.deed.label())})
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
            "turn_owner":self.id(self.turn),"summary":self.instruction(),"declaration":self.intention(),"last_result":self.last,"victory":self.victory()});
        if self.stage == Stage::Mode {
            data["role_names"] = json!(Role::ALL.map(|r|json!({"id":r.key(),"name":r.name()})));
        }
        data.as_object_mut().unwrap().retain(|_, value| !value.is_null() && value != "");
        data
    }
    fn faction(&self,i:usize)->Option<&'static str>{
        if !self.reform || matches!(self.stage,Stage::Finance|Stage::Envoy|Stage::Starter|Stage::Allegiance){return None}
        Some(if self.seats[i].reformist{"reformist"}else{"loyalist"})
    }
    fn my_seat(&self,v:&ViewerContext)->Option<usize>{if v.access==ViewerAccess::Player{self.index(&v.viewer_id)}else{None}}
    fn privileged(v:&ViewerContext)->bool{matches!(v.access,ViewerAccess::GameMaster|ViewerAccess::AuthorizedReplay|ViewerAccess::AuthorizedSpectator)}
    fn seat_private(&self,i:usize)->Value{
        let s=&self.seats[i];
        let seen=s.last_inspection.as_ref().map(|p|json!({"target_id":self.id(p.target),"turn":p.turn,"role":p.role}));
        let mut data = json!({"hand":private_cards(&s.hand),"last_inspection":seen});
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
                if let Some(o)=offers.iter().find(|o|o.field==Some("card_id") && o.values.contains(&c.id)){face.pick=Some(pick(o,&c.id))}
                face
            }).collect();
            if !hand.is_empty(){zones.push(zone("hand",TableSlot::Hand,offers.iter().find(|o|o.field==Some("card_id")).map_or("你的势力牌",|o|o.label),hand))}
        }
        for o in offers.iter().filter(|o|o.field==Some("choice")){
            let choices=o.values.iter().map(|s|{let label=choice_label(s);let asset=Role::from_key(s).map_or_else(||String::from(s.as_str()),|r|self.face(r));let mut c=card(&asset,label);c.caption=Some(label.into());c.pick=Some(pick(o,s));c}).collect();
            zones.push(zone(o.key,TableSlot::Choices,o.label,choices));
        }
        let instruction=self.instruction();
        UiDirective::TableScene{seats,zones,center_note:Some(match self.intention(){Some(p)=>format!("{p} ｜ {instruction}"),None=>instruction})}
    }
    pub(crate) fn project(&self,v:&ViewerContext)->ProjectedView {
        let mine=self.my_seat(v);let offers=mine.map(|i|self.offers(i)).unwrap_or_default();
        let mut ui=vec![];
        if !offers.is_empty(){ui.push(UiDirective::ActionBar)}
        for o in offers.iter().filter(|o|o.field==Some("target_id")){ui.push(UiDirective::TargetSelector{action_type:o.key.into(),target_ids:o.values.clone(),min_targets:1,max_targets:1,confirm:true})}
        if let Some(i)=mine{ui.push(UiDirective::SecretDrawer{entries:self.secrets(i),press_to_reveal:true})}else if Self::privileged(v){ui.push(UiDirective::SecretDrawer{entries:(0..self.seats.len()).flat_map(|i|self.secrets(i)).collect(),press_to_reveal:false})}
        ui.push(self.scene(mine,&offers));
        ProjectedView {room_id:self.room.clone(),viewer_id:v.viewer_id.clone(),phase:self.stage.key().into(),phase_seq:0,round_num:self.turn_no,floor_mode:FloorMode::Sequential,
            active_speaker_id:self.active().map(|i|self.id(i).into()),players:self.seats.iter().map(|s|s.info.clone()).collect(),
            public_state:self.public(),private_state:self.private(v),allowed_actions:offers.iter().map(Offer::allowed).collect(),ui_directives:ui}
    }
}
