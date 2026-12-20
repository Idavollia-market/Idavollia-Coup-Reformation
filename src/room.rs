//! 法庭公开房规。轮选留牌与先手的阵营决定保留给本人。
use crate::{
    cards::Role,
    state::{Board, Stage},
};
use alloc::{string::String, vec::Vec};
use plugin_sdk::{PluginRng, abi::*};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Rules {
    mode: Option<String>,
    finance: Option<Role>,
    envoy: Option<Role>,
    starter: Option<usize>,
    draft: bool,
    alternate: bool,
}

impl Board {
    pub(crate) fn open(
        &mut self,
        config: Value,
        rng: &mut impl PluginRng,
        events: &mut Vec<NewEvent>,
    ) -> Result<(), AbiError> {
        let invalid = || AbiError::new("invalid_config", "法庭玩法、角色或先手与参战席位不匹配");
        let rules: Rules = serde_json::from_value(config).map_err(|_| invalid())?;
        let mode = rules.mode.as_deref().unwrap_or("classic");
        self.reform = match mode {
            "classic" | "custom_classic" => false,
            "reformation" | "custom_reform" => true,
            _ => return Err(invalid()),
        };
        if mode.starts_with("custom") {
            self.finance = rules.finance.unwrap_or(Role::Duke);
            self.envoy = rules.envoy.unwrap_or(Role::Ambassador);
            if !matches!(
                self.finance,
                Role::Duke | Role::Bureaucrat | Role::Speculator
            ) || !matches!(
                self.envoy,
                Role::Ambassador | Role::Inquisitor | Role::Jester
            ) {
                return Err(invalid());
            }
        } else if self.reform {
            self.envoy = Role::Inquisitor;
        }
        let n = self.seats.len();
        self.turn = match rules.starter.unwrap_or(0) {
            0 => rng.gen_range_usize(0..n),
            i => self
                .seats
                .iter()
                .position(|s| s.info.seat_no as usize == i)
                .ok_or_else(invalid)?,
        };
        if rules.alternate {
            for (role, count) in Role::ALTERNATES {
                self.alt_art
                    .insert(role, 1 + rng.gen_range_usize(0..usize::from(count)) as u8);
            }
        }
        self.draft = n == 2 && rules.draft;
        self.last = alloc::format!(
            "本局使用{}和{}，{}先手。",
            self.finance.name(),
            self.envoy.name(),
            self.name(self.turn)
        );
        events.push(NewEvent {
            event_type: "mode_chosen".into(),
            actor_id: None,
            visibility: VisibilityScope::Public,
            payload: json!({"mode":mode,"summary":self.last,"draft":self.draft}),
        });
        if self.reform {
            self.stage = Stage::Allegiance;
        } else {
            self.deal(self.draft, rng, events);
        }
        Ok(())
    }
}
