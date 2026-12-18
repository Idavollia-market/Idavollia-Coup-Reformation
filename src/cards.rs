//! 角色、宣称与牌组。身份牌可以用来证明宣称，宣称本身不要求持牌。

use alloc::string::String;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role { Duke, Captain, Assassin, Contessa, Ambassador, Inquisitor, Jester, Bureaucrat, Speculator }

impl Role {
    pub(crate) const ALL: [Self; 9] = [Self::Duke, Self::Captain, Self::Assassin, Self::Contessa, Self::Ambassador, Self::Inquisitor, Self::Jester, Self::Bureaucrat, Self::Speculator];
    pub(crate) const ALTERNATES: [(Self, u8); 6] = [(Self::Duke, 5), (Self::Captain, 5), (Self::Assassin, 5), (Self::Contessa, 5), (Self::Ambassador, 5), (Self::Inquisitor, 6)];
    pub(crate) fn key(self) -> &'static str {
        match self { Self::Duke=>"duke",Self::Captain=>"captain",Self::Assassin=>"assassin",Self::Contessa=>"contessa",Self::Ambassador=>"ambassador",Self::Inquisitor=>"inquisitor",Self::Jester=>"jester",Self::Bureaucrat=>"bureaucrat",Self::Speculator=>"speculator" }
    }
    pub(crate) fn name(self) -> &'static str {
        match self { Self::Duke=>"公爵",Self::Captain=>"上尉",Self::Assassin=>"刺客",Self::Contessa=>"女爵",Self::Ambassador=>"大使",Self::Inquisitor=>"判官",Self::Jester=>"弄臣",Self::Bureaucrat=>"官僚",Self::Speculator=>"投机者" }
    }
    pub(crate) fn from_key(key: &str) -> Option<Self> { Self::ALL.into_iter().find(|r| r.key()==key) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Card { pub id: String, pub role: Role }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Deed { Income, Aid, Coup, Tax, Assassinate, Steal, Exchange, Inspect, ConvertSelf, ConvertOther, Embezzle, Juggle, Patronage, Speculate }

impl Deed {
    pub(crate) const ALL: [Self; 14] = [Self::Coup,Self::Income,Self::Aid,Self::Tax,Self::Assassinate,Self::Steal,Self::Exchange,Self::Inspect,Self::ConvertSelf,Self::ConvertOther,Self::Embezzle,Self::Juggle,Self::Patronage,Self::Speculate];
    pub(crate) fn key(self) -> &'static str {
        match self { Self::Income=>"income", Self::Aid=>"aid", Self::Coup=>"coup", Self::Tax=>"tax", Self::Assassinate=>"assassinate", Self::Steal=>"steal", Self::Exchange=>"exchange", Self::Inspect=>"inspect", Self::ConvertSelf=>"convert_self", Self::ConvertOther=>"convert_other", Self::Embezzle=>"embezzle",Self::Juggle=>"juggle",Self::Patronage=>"patronage",Self::Speculate=>"speculate" }
    }
    pub(crate) fn label(self) -> &'static str {
        match self { Self::Income=>"收入 · 取 1 币",Self::Aid=>"外资援助 · 取 2 币",Self::Coup=>"政变 · 付 7 币",Self::Tax=>"公爵 · 税收 3 币",Self::Assassinate=>"刺客 · 刺杀（3 币）",Self::Steal=>"上尉 · 偷窃至多 2 币",Self::Exchange=>"交换角色牌",Self::Inspect=>"判官 · 检视一张牌",Self::ConvertSelf=>"转化自己 · 付 1 币",Self::ConvertOther=>"转化他人 · 付 2 币",Self::Embezzle=>"挪用全部储备金",Self::Juggle=>"弄臣 · 骚乱",Self::Patronage=>"官僚 · 共赢",Self::Speculate=>"投机者 · 投机" }
    }
    pub(crate) fn targeted(self) -> bool { matches!(self,Self::Coup|Self::Assassinate|Self::Steal|Self::Inspect|Self::ConvertOther|Self::Juggle) }
    pub(crate) fn cost(self) -> u32 { match self {Self::Coup=>7,Self::Assassinate=>3,Self::ConvertSelf=>1,Self::ConvertOther=>2,_=>0} }
    pub(crate) fn role(self, envoy: Role, finance: Role) -> Option<Role> {
        Some(match self {Self::Tax=>Role::Duke,Self::Assassinate=>Role::Assassin,Self::Steal=>Role::Captain,Self::Exchange=>envoy,Self::Inspect=>Role::Inquisitor,Self::Embezzle=>finance,Self::Juggle=>Role::Jester,Self::Patronage=>Role::Bureaucrat,Self::Speculate=>Role::Speculator,_=>return None})
    }
}
