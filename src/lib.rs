//! 《政变：改革》规则插件。使用宿主随机流，按席位裁剪法庭与私密响应。

#![cfg_attr(not(test), no_std)]

extern crate alloc;
#[cfg(not(test))]
extern crate std;

mod cards;
mod room;
mod state;
mod options;
mod actions;
mod view;
mod presentation;

use alloc::{collections::BTreeSet, vec};
use plugin_sdk::{AtpPlugin,PluginRng,abi::*,export_plugin};
use state::Board;

/// 基础版、改革扩展与可选推广角色的无状态裁判。
#[derive(Default)]
pub struct CoupReformation;

impl AtpPlugin for CoupReformation {
    fn init_game(&self,mut input:InitGameInput,rng:&mut impl PluginRng)->Result<InitGameOutput,AbiError>{
        input.players.retain(|p|p.player_type!=PlayerType::Gm);
        input.players.sort_by_key(|p|p.seat_no);
        let mut ids=BTreeSet::new();let mut seats=BTreeSet::new();
        if !(2..=10).contains(&input.players.len()) || input.players.iter().any(|p|p.seat_no==0 || p.id.trim().is_empty() || p.display_name.trim().is_empty() ||
            p.player_type==PlayerType::Npc || !ids.insert(&p.id) || !seats.insert(p.seat_no)){
            return Err(AbiError::new("invalid_players","需要 2 至 10 个有效参战席位，座号和玩家标识须唯一。"))
        }
        let identities=input.players.iter().map(|p|(p.id.clone(),PlayerIdentity{role_id:Some("player".into()),team_id:None})).collect();
        let mut board=Board::new(input.room_id,input.players);
        let mut events=vec![];
        board.open(input.config,rng,&mut events)?;
        Ok(InitGameOutput{state:PluginState{phase:board.phase(),data:board.encode()?,identities},events})
    }
    fn project_view(&self,input:ProjectViewInput)->Result<ProjectedView,AbiError>{ Ok(Board::decode(input.state.data)?.project(&input.viewer)) }
    fn project_presentation(&self,input:ProjectPresentationInput)->Result<Option<Presentation>,AbiError>{Ok(presentation::project(&input.viewer,&input.step_events))}
    fn validate_action(&self,input:ValidateActionInput)->Result<ValidationResult,AbiError>{
        Ok(match Board::decode(input.state)?.validate(&input.actor_id,&input.action){Ok(())=>ValidationResult::Valid,Err(msg)=>ValidationResult::Invalid{code:"illegal_action".into(),message:msg.into(),hint: Some("请核对当前宣称、可响应席位与费用。需要指定目标时，只能选择本次行动列出的合法席位。".into())}})
    }
    fn apply_action(&self,input:ApplyActionInput,rng:&mut impl PluginRng)->Result<ApplyActionOutput,AbiError>{
        let mut state=input.state;let mut board=Board::decode(state.data)?;
        board.validate(&input.actor_id,&input.action).map_err(|msg|AbiError::new("illegal_action",msg))?;
        let mut events=vec![];board.apply(&input.action,rng,&mut events);
        let phase=board.phase();
        let reenter_phase=phase.name==state.phase.name && phase.round_num==state.phase.round_num &&
            (phase.active_speaker_id!=state.phase.active_speaker_id || phase.name=="exchange" || input.action.action_type=="speak");
        state.phase=phase;state.data=board.encode()?;
        Ok(ApplyActionOutput{state,events,reenter_phase})
    }
    fn check_victory(&self,input:CheckVictoryInput)->Result<Option<VictoryResult>,AbiError>{Ok(Board::decode(input.state)?.victory())}
    fn get_fallback_action(&self,input:FallbackActionInput)->Result<Option<GameAction>,AbiError>{Ok(Board::decode(input.state.data)?.fallback(&input.actor_id))}
}

export_plugin!(CoupReformation);

#[cfg(test)]
mod tests;
