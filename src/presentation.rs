//! 桌面演出只消费宿主交给当前查看者的本步事件。公开翻面与暗交牌使用不同锚点。

use alloc::format;
use plugin_sdk::{abi::*, CueBuilder, PresentationBuilder};
use crate::cards::Role;

pub(crate) fn project(viewer:&ViewerContext,events:&[GameEvent])->Option<Presentation>{
    let seq=events.last()?.seq;
    let mut batch=PresentationBuilder::new(format!("coup-{seq}"));
    for e in events{
        let Some(actor)=e.actor_id.as_deref() else {continue};
        let p=&e.payload;
        // 判定独立成拍，避免遮住紧随其后的自证飞牌。
        let title = match e.event_type.as_str() {
            "declared" if p["challengeable"] == true => Some("行动宣称"),
            "declared" => Some("行动宣告"),
            "block_claimed" => Some("阻止宣称"),
            "challenged" => Some("提出质疑"),
            "challenge_won" => Some("质疑成立"),
            "claim_proved" => Some("自证成功"),
            "blocked" => Some("阻止生效"),
            _ => None,
        };
        if e.visibility == VisibilityScope::Public {
            if let (Some(title), Some(text)) = (title, p["summary"].as_str()) {
                batch.push(CueBuilder::new(MotionKind::Phase).title(title).detail(text).hold_ms(1600)).next_group();
            }
        }
        match e.event_type.as_str(){
            "influence_lost"=>{
                let role=Role::from_key(p["role"].as_str()?)?;let slot=p["slot"].as_str()?;
                let own_id=if viewer.access==ViewerAccess::Player && viewer.viewer_id==actor {
                    events.iter().find(|x|x.event_type=="loss_origin" && x.actor_id.as_deref()==Some(actor)).and_then(|x|x.payload["card_id"].as_str())
                }else{None};
                let from=own_id.map(BoardAnchor::instance).unwrap_or_else(||BoardAnchor::seat(actor));
                batch.push(CueBuilder::new(MotionKind::Move).from(from).to(BoardAnchor::instance(slot))
                    .subject(MotionSubject::asset(role.key(),Some(role.name().into()))).face(CardFace::Up).title("失去势力")).next_group();
            }
            "card_returned"=>{
                let own_id=if viewer.access==ViewerAccess::Player && viewer.viewer_id==actor {
                    events.iter().find(|x|x.event_type=="return_origin" && x.actor_id.as_deref()==Some(actor)).and_then(|x|x.payload["card_id"].as_str())
                }else{None};
                let from=own_id.map(BoardAnchor::instance).unwrap_or_else(||BoardAnchor::seat(actor));
                batch.push(CueBuilder::new(MotionKind::Move).from(from).to(BoardAnchor::pile("court"))
                    .subject(MotionSubject::asset("back",Some("暗洗回法庭".into()))).face(CardFace::Down)).next_group();
            }
            "card_lent"=>{
                let to_id=p["to"].as_str()?;
                let from_card=if viewer.access==ViewerAccess::Player && viewer.viewer_id==actor {
                    events.iter().find(|x|x.event_type=="card_lent_origin" && x.actor_id.as_deref()==Some(actor)).and_then(|x|x.payload["card_id"].as_str())
                }else{None};
                let to_card=if viewer.access==ViewerAccess::Player && viewer.viewer_id==to_id {
                    events.iter().find(|x|x.event_type=="influence_received" && x.actor_id.as_deref()==Some(to_id)).and_then(|x|x.payload["card_id"].as_str())
                }else{None};
                let from=from_card.map(BoardAnchor::instance).unwrap_or_else(||BoardAnchor::seat(actor));
                let to=to_card.map(BoardAnchor::instance).unwrap_or_else(||BoardAnchor::seat(to_id));
                batch.push(CueBuilder::new(MotionKind::Move).from(from).to(to)
                    .subject(MotionSubject::asset("back",Some("暗交势力牌".into()))).face(CardFace::Down)).next_group();
            }
            "card_shown_privately"=>{
                batch.push(CueBuilder::new(MotionKind::Move).from(BoardAnchor::seat(actor)).to(BoardAnchor::seat(p["to"].as_str()?))
                    .subject(MotionSubject::asset("back",Some("暗交势力牌".into()))).face(CardFace::Down)).next_group();
            }
            "inspected" if viewer.access==ViewerAccess::Player && viewer.viewer_id==actor=>{
                let r=Role::from_key(p["role"].as_str()?)?;
                // 等公开的暗交飞牌结束后，只有判官本人在暗屉中看到正面。
                batch.push(CueBuilder::new(MotionKind::Peek).to(BoardAnchor::slot("secret_drawer")).subject(MotionSubject::asset(r.key(),Some(r.name().into()))).face(CardFace::Up).title("私密检视")).next_group();
            }
            "claim_proved"=>{
                for r in p["roles"].as_array()?.iter().filter_map(|v|Role::from_key(v.as_str()?)){
                    batch.push(CueBuilder::new(MotionKind::Move).from(BoardAnchor::seat(actor)).to(BoardAnchor::pile("court"))
                        .subject(MotionSubject::asset(r.key(),Some(r.name().into()))).face(CardFace::Up).title("展示后洗回法庭"));
                }
                batch.next_group().push(CueBuilder::new(MotionKind::Shuffle).to(BoardAnchor::pile("court")).subject(MotionSubject::asset("back",None))).next_group();
            }
            "stolen" if p["amount"].as_u64().unwrap_or(0)>0=>{
                batch.push(CueBuilder::new(MotionKind::Move).from(BoardAnchor::seat(p["target_id"].as_str()?)).to(BoardAnchor::seat(actor))
                    .subject(MotionSubject::asset("coin",Some(format!("{} 币",p["amount"])))).title("偷窃")).next_group();
            }
            "exiled"=>{batch.push(CueBuilder::new(MotionKind::Eliminate).to(BoardAnchor::seat(actor)).title("流放")).next_group();}
            "converted"=>{
                let asset=if p["reformist"].as_bool()?{"reformist"}else{"loyalist"};
                batch.push(CueBuilder::new(MotionKind::Flip).to(BoardAnchor::seat(p["target_id"].as_str()?)).subject(MotionSubject::asset(asset,None)).face(CardFace::Up).title("转化阵营")).next_group();
            }
            _=>{}
        }
    }
    batch.build()
}
