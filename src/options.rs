//! 合法动作表同时驱动服务端校验、AI 兜底、桌面点选与操作栏。

use alloc::{string::String, vec, vec::Vec};
use plugin_sdk::abi::*;
use serde_json::{Value,json};
use crate::{cards::{Deed, Role},state::{Board, Stage}};

pub(crate) struct Offer {
    pub key:&'static str, pub label:&'static str, pub field:Option<&'static str>, pub values:Vec<String>, pub free_text:bool,
}
impl Offer {
    fn button(key:&'static str,label:&'static str)->Self {Self{key,label,field:None,values:vec![],free_text:false}}
    fn pick(key:&'static str,label:&'static str,field:&'static str,values:Vec<String>)->Self {Self{key,label,field:Some(field),values,free_text:false}}
    fn select(key:&'static str,label:&'static str,values:&[&str])->Self {Self::pick(key,label,"choice",values.iter().map(|s|String::from(*s)).collect())}
    fn speak()->Self {Self{key:"speak",label:"公开发言",field:None,values:vec![],free_text:true}}
    pub(crate) fn allowed(&self, board: &Board) -> AllowedAction {
        if self.free_text {
            return AllowedAction {
                action_type: self.key.into(),
                label: self.label.into(),
                payload_schema: json!({"type":"object","x-channel":"turn","properties":{"content":{"title":self.label,"type":"string","minLength":1,"maxLength":400}},"required":["content"],"additionalProperties":false}),
            };
        }
        let mut properties = json!({});
        let mut required = vec![];
        if let Some(field) = self.field {
            properties[field] = match field {
                "target_id" => {
                    let options: Vec<Value> = self
                        .values
                        .iter()
                        .map(|id| {
                            let title = board.index(id).map_or(id.as_str(), |idx| board.name(idx));
                            json!({"const": id, "title": title})
                        })
                        .collect();
                    json!({"title": self.label, "type": "string", "oneOf": options})
                }
                "choice" => {
                    let options: Vec<Value> = self
                        .values
                        .iter()
                        .map(|val| json!({"const": val, "title": crate::view::choice_label(val)}))
                        .collect();
                    json!({"title": self.label, "type": "string", "oneOf": options})
                }
                _ => json!({"title": self.label, "type": "string", "enum": self.values}),
            };
            required.push(field);
        }
        AllowedAction {
            action_type: self.key.into(),
            label: self.label.into(),
            payload_schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
        }
    }
    pub(crate) fn first(&self)->GameAction {
        let mut payload=json!({});
        if self.free_text {
            payload["content"]=json!("我准备继续行动。");
        } else if let Some(field)=self.field {
            payload[field]=json!(self.values[0]);
        }
        GameAction{action_type:self.key.into(),payload,client_req_id:None,expected_phase_seq:None}
    }
}

impl Board {
    fn cards_offer(&self,i:usize,key:&'static str,label:&'static str,role:Option<Role>)->Option<Offer>{
        let ids:Vec<_>=self.seats[i].hand.iter().filter(|c|role.is_none_or(|r|r==c.role)).map(|c|c.id.clone()).collect();
        (!ids.is_empty()).then(||Offer::pick(key,label,"card_id",ids))
    }
    fn targets(&self,key:&'static str,label:&'static str,seats:impl Iterator<Item=usize>)->Option<Offer>{
        let ids:Vec<_>=seats.map(|i|String::from(self.id(i))).collect();
        (!ids.is_empty()).then(||Offer::pick(key,label,"target_id",ids))
    }
    fn deed_offer(&self,d:Deed)->Option<Offer>{
        use Deed::*;
        let i=self.turn;
        let coins=self.seats[i].coins;
        if coins<d.cost() || (coins>=10 && d!=Coup){return None}
        let enabled=match d {
            Tax=>self.finance==Role::Duke,Patronage=>self.finance==Role::Bureaucrat,Speculate=>self.finance==Role::Speculator,
            Exchange=>self.envoy!=Role::Jester,Inspect=>self.envoy==Role::Inquisitor,Juggle=>self.envoy==Role::Jester,
            ConvertSelf|ConvertOther|Embezzle=>self.reform,_=>true,
        };
        if !enabled { return None }
        if d.targeted() {
            self.targets(d.key(),d.label(),self.clockwise(i).filter(|&j|self.alive(j) && (!matches!(d,Coup|Steal|Assassinate) || self.rivals(i,j))))
        } else { Some(Offer::button(d.key(),d.label())) }
    }
    pub(crate) fn block_roles(&self,by:usize)->Vec<Role>{
        let p=self.declaration();
        match p.deed {
            Deed::Aid if by!=self.turn && self.rivals(by,self.turn)=>vec![self.finance],
            Deed::Assassinate if Some(by)==p.target=>vec![Role::Contessa],
            Deed::Steal if Some(by)==p.target=>vec![Role::Captain,self.envoy],
            Deed::Juggle if Some(by)==p.target=>vec![Role::Jester],
            _=>vec![],
        }
    }
    pub(crate) fn offers(&self,by:usize)->Vec<Offer>{
        if self.active()!=Some(by){return vec![]}
        use Stage::*;
        let mut out = match self.stage{
            Allegiance=>vec![Offer::select("allegiance","选择先手阵营",&["loyalist","reformist"])],
            Draft{..}=>self.cards_offer(by,"draft","秘密保留一张",None).into_iter().collect(),
            Turn=>Deed::ALL.into_iter().filter_map(|d|self.deed_offer(d)).collect(),
            Challenge{..}=>vec![Offer::button("pass","放弃质疑"),Offer::button("challenge","提出质疑")],
            Block{..}=>vec![Offer::button("pass","放行"),Offer::pick("block","宣称角色并阻止","choice",self.block_roles(by).iter().map(|r|r.key().into()).collect())],
            Prove{claim,..}=>{
                let role=self.claim_role(claim);
                let mut out:Vec<_>=if self.negative(claim){
                    if self.seats[by].hand.iter().all(|c|c.role!=role) {vec![Offer::button("prove_absence","展示全部手牌以自证")]}else{vec![]}
                }else{self.cards_offer(by,"prove","展示所宣称的身份",Some(role)).into_iter().collect()};
                out.push(Offer::button("concede","认败并失去一点势力"));out
            }
            Loss { next, .. } => {
                let label = if self.seats[by].hand.len() == 1 {
                    "翻开最后一张势力牌并出局"
                } else if matches!(next, crate::state::Resume::BlockFails { .. })
                    && self.declaration().deed == Deed::Assassinate {
                    "阻止失败，先翻一张，再结算刺杀"
                } else {
                    "翻开并失去一张势力牌"
                };
                self.cards_offer(by, "lose", label, None).into_iter().collect()
            }
            ReturnCourt{..}=>self.cards_offer(by,"return_court","选择一张洗回法庭",None).into_iter().collect(),
            GiveBack{..}=>self.cards_offer(by,"give_back","选择一张暗交给目标",None).into_iter().collect(),
            ShowInspector{..}=>self.cards_offer(by,"show_card","选择一张仅供判官检视",None).into_iter().collect(),
            InspectDecision=>vec![Offer::button("let_keep","交还原牌"),Offer::button("replace","强制更换此牌")],
            LendJester{..}=>self.cards_offer(by,"lend","选择一张暗交给弄臣",None).into_iter().collect(),
            Gift=>self.targets("gift","交给另一人 1 币",self.clockwise(by).filter(|&i|self.alive(i))).into_iter().collect(),
            Over=>vec![],
        };
        let can_speak = !self.spoken
            && matches!(self.stage, Turn | Challenge { .. } | Block { .. } | Prove { .. })
            && !(self.stage == Turn && self.seats[by].coins >= 10);
        if can_speak {
            out.push(Offer::speak());
        }
        out
    }
    /// 未轮到的席位和旁观者没有兜底动作；优先政变，其次收入，确保无人响应也能完局。
    pub(crate) fn fallback(&self,actor:&str)->Option<GameAction>{self.offers(self.index(actor)?).first().map(Offer::first)}
    pub(crate) fn validate(&self,actor:&str,action:&GameAction)->Result<(),&'static str>{
        let i=self.index(actor).ok_or("不是本局参战席位")?;
        if self.active()!=Some(i){return Err("当前没有轮到你行动或响应")}
        let offer=self.offers(i).into_iter().find(|m|m.key==action.action_type).ok_or("当前阶段、费用或牌组不允许这个动作")?;
        let obj=action.payload.as_object().ok_or("动作载荷必须为对象")?;
        if offer.free_text {
            if obj.len() != 1 {
                return Err("公开发言只能包含 content 字段");
            }
            let Some(text) = obj.get("content").and_then(Value::as_str) else {
                return Err("公开发言正文须为文本");
            };
            let trimmed = text.trim();
            if trimmed.is_empty() || text.chars().count() > 400 || text.chars().any(char::is_control) {
                return Err("公开发言须为 1 至 400 个可见字符");
            }
            if self.seats[i].hand.iter().any(|c| text.contains(&c.id)) || text.contains("influence-") {
                return Err("公开发言不得包含手牌内部编号");
            }
            return Ok(());
        }
        match offer.field {
            None if obj.is_empty()=>Ok(()),
            Some(field) if obj.len()==1 && obj.get(field).and_then(Value::as_str).is_some_and(|s|offer.values.iter().any(|v|v==s))=>Ok(()),
            _=>Err("请选择本次提供的选项、合法目标或自己的候选牌"),
        }
    }
}
