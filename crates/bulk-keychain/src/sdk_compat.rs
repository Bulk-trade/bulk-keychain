//! Canonical BULK-SDK-compatible serialization.

use crate::types::*;
use crate::{Error, Result};
use serde::ser::{SerializeStruct, SerializeTuple};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const SCALE: f64 = 1e8;
pub(crate) const SCHEMA_6_PREFIX: &[u8; 21] = b"\xff\xff\xff\xff\xff\xff\xff\xffbulk-actions\x06";

// The SDK selects the highest schema required anywhere in the action tree.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
enum SigningLayout {
    #[default]
    Legacy,
    LegacyEmbedded,
    Slippage,
    BuilderCodes,
    Conditional,
    LiquidatorConfig,
    Framed,
}

impl SigningLayout {
    fn prefix(self) -> &'static [u8] {
        match self {
            Self::Legacy | Self::LegacyEmbedded => &[],
            Self::Slippage => b"\xff\xff\xff\xff\xff\xff\xff\xffbulk-actions\x02",
            Self::BuilderCodes => b"\xff\xff\xff\xff\xff\xff\xff\xffbulk-actions\x03",
            Self::Conditional => b"\xff\xff\xff\xff\xff\xff\xff\xffbulk-actions\x04",
            Self::LiquidatorConfig => b"\xff\xff\xff\xff\xff\xff\xff\xffbulk-actions\x05",
            Self::Framed => SCHEMA_6_PREFIX,
        }
    }
}

mod serde_hash {
    use super::*;

    pub fn serialize<S: Serializer>(
        val: &Hash,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.serialize_str(&val.to_base58())
        } else {
            val.as_bytes().serialize(serializer)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Hash, D::Error> {
        Hash::deserialize(deserializer)
    }
}

mod serde_pubkey {
    use super::*;

    pub fn serialize<S: Serializer>(
        val: &Pubkey,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.serialize_str(&val.to_base58())
        } else {
            val.as_bytes().serialize(serializer)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Pubkey, D::Error> {
        Pubkey::deserialize(deserializer)
    }
}

struct SdkPubkey<'a>(&'a Pubkey);

impl Serialize for SdkPubkey<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serde_pubkey::serialize(self.0, serializer)
    }
}

mod serde_pubkey_vec {
    use super::*;

    pub fn serialize<S: Serializer>(
        vals: &[Pubkey],
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            vals.iter()
                .map(Pubkey::to_base58)
                .collect::<Vec<_>>()
                .serialize(serializer)
        } else {
            vals.iter()
                .map(Pubkey::as_bytes)
                .collect::<Vec<_>>()
                .serialize(serializer)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Vec<Pubkey>, D::Error> {
        Vec::deserialize(deserializer)
    }
}

mod serde_safe_f64 {
    use super::*;

    pub fn serialize<S: Serializer>(
        val: &f64,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let units = safe_f64_units(*val)?;
        if serializer.is_human_readable() {
            serializer.serialize_str(&val.to_string())
        } else {
            serializer.serialize_u64(units)
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonDecimal {
    Number(f64),
    String(String),
}

impl JsonDecimal {
    fn into_f64<E: serde::de::Error>(self) -> std::result::Result<f64, E> {
        match self {
            Self::Number(value) => Ok(value),
            Self::String(value) => value.parse().map_err(E::custom),
        }
    }
}

fn deserialize_number<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<f64, D::Error> {
    JsonDecimal::deserialize(deserializer)?.into_f64()
}

fn deserialize_optional_number<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<f64>, D::Error> {
    Option::<JsonDecimal>::deserialize(deserializer)?
        .map(JsonDecimal::into_f64)
        .transpose()
}

fn deserialize_fixed_amount<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<u64, D::Error> {
    let amount = deserialize_number(deserializer)?;
    safe_f64_units::<serde_json::Error>(amount).map_err(serde::de::Error::custom)
}

// The SDK accepts an omitted builder code or an object on limit and market orders.
fn deserialize_builder_code<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<TxCommission>, D::Error> {
    TxCommission::deserialize(deserializer).map(Some)
}

struct SafeF64(f64);

fn safe_f64_units<E: serde::ser::Error>(value: f64) -> std::result::Result<u64, E> {
    let units = (value * SCALE).round();
    if units >= 1.0 && units < u64::MAX as f64 {
        Ok(units as u64)
    } else {
        Err(E::custom(format!(
            "order decimal must be finite, positive, and within fixed-point range: {value}"
        )))
    }
}

impl Serialize for SafeF64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serde_safe_f64::serialize(&self.0, serializer)
    }
}

mod serde_opt_f64 {
    use super::*;

    pub fn serialize<S: Serializer>(
        val: &Option<f64>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match val {
            None => serializer.serialize_none(),
            Some(v) => {
                let units = safe_f64_units(*v)?;
                if serializer.is_human_readable() {
                    serializer.serialize_str(&v.to_string())
                } else {
                    serializer.serialize_some(&units)
                }
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxCommission {
    #[serde(with = "serde_pubkey")]
    to: Pubkey,
    fee: u8,
}

impl TryFrom<Commission> for TxCommission {
    type Error = Error;

    fn try_from(value: Commission) -> Result<Self> {
        if value.fee == 0 || value.fee > MAX_COMMISSION_FEE_BPS {
            return Err(Error::InvalidOrder(
                "builder-code fee must be 1..=15 bps".to_string(),
            ));
        }
        Ok(Self {
            to: value.to,
            fee: value.fee,
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxMarketOrder {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "b")]
    is_buy: bool,
    #[serde(rename = "sz", deserialize_with = "deserialize_number")]
    size: f64,
    #[serde(rename = "r")]
    reduce_only: bool,
    #[serde(rename = "i", default)]
    iso: bool,
    #[serde(
        rename = "builderCode",
        default,
        deserialize_with = "deserialize_builder_code"
    )]
    commission: Option<TxCommission>,
    #[serde(default, deserialize_with = "deserialize_optional_number")]
    slippage: Option<f64>,
    #[serde(skip)]
    layout: SigningLayout,
}

impl Serialize for TxMarketOrder {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            let mut state = serializer.serialize_struct(
                "MarketOrder",
                5 + usize::from(self.commission.is_some()) + usize::from(self.slippage.is_some()),
            )?;
            state.serialize_field("c", &self.symbol)?;
            state.serialize_field("b", &self.is_buy)?;
            state.serialize_field("sz", &SafeF64(self.size))?;
            state.serialize_field("r", &self.reduce_only)?;
            state.serialize_field("i", &self.iso)?;
            if let Some(commission) = &self.commission {
                state.serialize_field("builderCode", commission)?;
            }
            if let Some(slippage) = self.slippage {
                state.serialize_field("slippage", &SafeF64(slippage))?;
            }
            state.end()
        } else {
            let include_commission = self.layout != SigningLayout::Legacy;
            let include_slippage = self.layout >= SigningLayout::Slippage;
            let mut tuple = serializer.serialize_tuple(
                5 + usize::from(include_commission) + usize::from(include_slippage),
            )?;
            tuple.serialize_element(&self.symbol)?;
            tuple.serialize_element(&self.is_buy)?;
            tuple.serialize_element(&SafeF64(self.size))?;
            tuple.serialize_element(&self.reduce_only)?;
            tuple.serialize_element(&self.iso)?;
            if include_commission {
                tuple.serialize_element(&self.commission)?;
            }
            if include_slippage {
                tuple.serialize_element(&self.slippage.map(SafeF64))?;
            }
            tuple.end()
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxLimitOrder {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "b")]
    is_buy: bool,
    #[serde(rename = "px", deserialize_with = "deserialize_number")]
    price: f64,
    #[serde(rename = "sz", deserialize_with = "deserialize_number")]
    size: f64,
    tif: TimeInForce,
    #[serde(rename = "r")]
    reduce_only: bool,
    #[serde(rename = "i", default)]
    iso: bool,
    #[serde(
        rename = "builderCode",
        default,
        deserialize_with = "deserialize_builder_code"
    )]
    commission: Option<TxCommission>,
    #[serde(skip)]
    layout: SigningLayout,
}

impl Serialize for TxLimitOrder {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let include_commission = self.layout != SigningLayout::Legacy;
        let mut state =
            serializer.serialize_struct("TxLimitOrder", 7 + usize::from(include_commission))?;
        state.serialize_field("c", &self.symbol)?;
        state.serialize_field("b", &self.is_buy)?;
        state.serialize_field("px", &SafeF64(self.price))?;
        state.serialize_field("sz", &SafeF64(self.size))?;
        state.serialize_field("tif", &self.tif)?;
        state.serialize_field("r", &self.reduce_only)?;
        state.serialize_field("i", &self.iso)?;
        if include_commission {
            state.serialize_field("commission", &self.commission)?;
        }
        state.end()
    }
}

#[derive(Clone, Debug, Serialize)]
struct TxOrderHashMarketOrder {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "b")]
    is_buy: bool,
    #[serde(rename = "sz", with = "serde_safe_f64")]
    size: f64,
    #[serde(rename = "r")]
    reduce_only: bool,
    #[serde(rename = "i")]
    iso: bool,
    #[serde(
        rename = "slippage",
        with = "serde_opt_f64",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    slippage: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
struct TxOrderHashLimitOrder {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "b")]
    is_buy: bool,
    #[serde(rename = "px", with = "serde_safe_f64")]
    price: f64,
    #[serde(rename = "sz", with = "serde_safe_f64")]
    size: f64,
    #[serde(rename = "tif")]
    tif: TimeInForce,
    #[serde(rename = "r")]
    reduce_only: bool,
    #[serde(rename = "i")]
    iso: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxModifyOrder {
    #[serde(with = "serde_hash", rename = "oid")]
    order_id: Hash,
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "sz", deserialize_with = "deserialize_fixed_amount")]
    fixed_amount: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxCancelOrder {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(with = "serde_hash", rename = "oid")]
    oid: Hash,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxCancelAll {
    #[serde(rename = "c")]
    symbols: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxPrice {
    #[serde(rename = "t")]
    timestamp: u64,
    #[serde(rename = "c")]
    asset: String,
    #[serde(rename = "px")]
    price: f64,
    #[serde(rename = "bv", default)]
    buy_volume: f64,
    #[serde(rename = "sv", default)]
    sell_volume: f64,
    #[serde(skip)]
    framed: bool,
}

impl Serialize for TxPrice {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(if self.framed { 5 } else { 3 })?;
        tuple.serialize_element(&self.timestamp)?;
        tuple.serialize_element(&self.asset)?;
        tuple.serialize_element(&self.price)?;
        if self.framed {
            tuple.serialize_element(&self.buy_volume)?;
            tuple.serialize_element(&self.sell_volume)?;
        }
        tuple.end()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxPythPrice {
    #[serde(rename = "t")]
    timestamp: u64,
    #[serde(rename = "fi")]
    id: u64,
    #[serde(rename = "px")]
    px: u64,
    #[serde(rename = "e")]
    exponent: i16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxPythOracle {
    oracles: Vec<TxPythPrice>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxStop {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "d")]
    is_buy: bool,
    #[serde(rename = "sz", deserialize_with = "deserialize_number")]
    size: f64,
    #[serde(rename = "tr", deserialize_with = "deserialize_number")]
    trigger_price: f64,
    #[serde(
        rename = "lim",
        default,
        deserialize_with = "deserialize_optional_number"
    )]
    limit_price: Option<f64>,
    #[serde(rename = "i", default)]
    iso: bool,
    #[serde(rename = "builderCode")]
    commission: Option<TxCommission>,
    #[serde(default, deserialize_with = "deserialize_optional_number")]
    slippage: Option<f64>,
}

impl Serialize for TxStop {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            let mut state =
                serializer.serialize_struct("Stop", 6 + usize::from(self.commission.is_some()))?;
            state.serialize_field("c", &self.symbol)?;
            state.serialize_field("d", &self.is_buy)?;
            state.serialize_field("sz", &SafeF64(self.size))?;
            state.serialize_field("tr", &SafeF64(self.trigger_price))?;
            state.serialize_field("lim", &self.limit_price.map(SafeF64))?;
            state.serialize_field("i", &self.iso)?;
            if let Some(commission) = &self.commission {
                state.serialize_field("builderCode", commission)?;
            }
            state.end()
        } else {
            let mut tuple = serializer.serialize_tuple(8)?;
            tuple.serialize_element(&self.symbol)?;
            tuple.serialize_element(&self.is_buy)?;
            tuple.serialize_element(&SafeF64(self.size))?;
            tuple.serialize_element(&SafeF64(self.trigger_price))?;
            tuple.serialize_element(&self.limit_price.map(SafeF64))?;
            tuple.serialize_element(&self.iso)?;
            tuple.serialize_element(&self.commission)?;
            tuple.serialize_element(&self.slippage.map(SafeF64))?;
            tuple.end()
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxRangeOco {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "d")]
    is_buy: bool,
    #[serde(rename = "sz", deserialize_with = "deserialize_number")]
    size: f64,
    #[serde(rename = "pmin", deserialize_with = "deserialize_number")]
    collar_min: f64,
    #[serde(rename = "pmax", deserialize_with = "deserialize_number")]
    collar_max: f64,
    #[serde(
        rename = "lmin",
        default,
        deserialize_with = "deserialize_optional_number"
    )]
    limit_min: Option<f64>,
    #[serde(
        rename = "lmax",
        default,
        deserialize_with = "deserialize_optional_number"
    )]
    limit_max: Option<f64>,
    #[serde(rename = "i", default)]
    iso: bool,
    #[serde(rename = "builderCode")]
    commission: Option<TxCommission>,
    #[serde(
        rename = "slSlippage",
        default,
        deserialize_with = "deserialize_optional_number"
    )]
    sl_slippage: Option<f64>,
    #[serde(
        rename = "tpSlippage",
        default,
        deserialize_with = "deserialize_optional_number"
    )]
    tp_slippage: Option<f64>,
}

impl Serialize for TxRangeOco {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            let mut state =
                serializer.serialize_struct("Range", 8 + usize::from(self.commission.is_some()))?;
            state.serialize_field("c", &self.symbol)?;
            state.serialize_field("d", &self.is_buy)?;
            state.serialize_field("sz", &SafeF64(self.size))?;
            state.serialize_field("pmin", &SafeF64(self.collar_min))?;
            state.serialize_field("pmax", &SafeF64(self.collar_max))?;
            state.serialize_field("lmin", &self.limit_min.map(SafeF64))?;
            state.serialize_field("lmax", &self.limit_max.map(SafeF64))?;
            state.serialize_field("i", &self.iso)?;
            if let Some(commission) = &self.commission {
                state.serialize_field("builderCode", commission)?;
            }
            state.end()
        } else {
            let mut tuple = serializer.serialize_tuple(11)?;
            tuple.serialize_element(&self.symbol)?;
            tuple.serialize_element(&self.is_buy)?;
            tuple.serialize_element(&SafeF64(self.size))?;
            tuple.serialize_element(&SafeF64(self.collar_min))?;
            tuple.serialize_element(&SafeF64(self.collar_max))?;
            tuple.serialize_element(&self.limit_min.map(SafeF64))?;
            tuple.serialize_element(&self.limit_max.map(SafeF64))?;
            tuple.serialize_element(&self.iso)?;
            tuple.serialize_element(&self.commission)?;
            tuple.serialize_element(&self.sl_slippage.map(SafeF64))?;
            tuple.serialize_element(&self.tp_slippage.map(SafeF64))?;
            tuple.end()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxTriggerBasket {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "d")]
    is_buy: bool,
    #[serde(
        rename = "tr",
        serialize_with = "serde_safe_f64::serialize",
        deserialize_with = "deserialize_number"
    )]
    trigger_price: f64,
    #[serde(rename = "actions")]
    actions: Vec<TxAction>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxOnFill {
    trigger: Box<TxAction>,
    #[serde(rename = "actions")]
    actions: Vec<TxAction>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxTrailingStop {
    #[serde(rename = "c")]
    symbol: String,
    #[serde(rename = "b")]
    is_buy: bool,
    #[serde(rename = "sz", deserialize_with = "deserialize_number")]
    size: f64,
    #[serde(rename = "trb")]
    trail_bps: u32,
    #[serde(rename = "stb")]
    step_bps: u32,
    #[serde(
        rename = "lim",
        default,
        deserialize_with = "deserialize_optional_number"
    )]
    limit_price: Option<f64>,
    #[serde(rename = "i", default)]
    iso: bool,
    #[serde(rename = "builderCode")]
    commission: Option<TxCommission>,
    #[serde(default, deserialize_with = "deserialize_optional_number")]
    slippage: Option<f64>,
}

impl Serialize for TxTrailingStop {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            let mut state = serializer
                .serialize_struct("Trailing", 7 + usize::from(self.commission.is_some()))?;
            state.serialize_field("c", &self.symbol)?;
            state.serialize_field("b", &self.is_buy)?;
            state.serialize_field("sz", &SafeF64(self.size))?;
            state.serialize_field("trb", &self.trail_bps)?;
            state.serialize_field("stb", &self.step_bps)?;
            state.serialize_field("lim", &self.limit_price.map(SafeF64))?;
            state.serialize_field("i", &self.iso)?;
            if let Some(commission) = &self.commission {
                state.serialize_field("builderCode", commission)?;
            }
            state.end()
        } else {
            let mut tuple = serializer.serialize_tuple(9)?;
            tuple.serialize_element(&self.symbol)?;
            tuple.serialize_element(&self.is_buy)?;
            tuple.serialize_element(&SafeF64(self.size))?;
            tuple.serialize_element(&self.trail_bps)?;
            tuple.serialize_element(&self.step_bps)?;
            tuple.serialize_element(&self.limit_price.map(SafeF64))?;
            tuple.serialize_element(&self.iso)?;
            tuple.serialize_element(&self.commission)?;
            tuple.serialize_element(&self.slippage.map(SafeF64))?;
            tuple.end()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxFaucet {
    #[serde(with = "serde_pubkey", rename = "u")]
    user: Pubkey,
    amount: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxAgentWalletCreation {
    #[serde(with = "serde_pubkey", rename = "a")]
    agent: Pubkey,
    #[serde(rename = "d")]
    delete: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxUpdateUserSettings {
    #[serde(rename = "m")]
    max_leverage: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct TxWhitelistFaucet {
    #[serde(with = "serde_pubkey")]
    target: Pubkey,
    whitelist: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct TxCreateSubAccount {
    name: String,
    #[serde(default)]
    margin_amount: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct TxRemoveSubAccount {
    #[serde(with = "serde_pubkey")]
    to_remove: Pubkey,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct TxRenameSubAccount {
    #[serde(with = "serde_pubkey", rename = "a", alias = "account")]
    account: Pubkey,
    #[serde(rename = "n", alias = "name")]
    name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum TxTransferKind {
    #[serde(rename = "internal")]
    Internal,
    #[serde(rename = "external")]
    External,
}

impl From<TransferKind> for TxTransferKind {
    #[inline]
    fn from(value: TransferKind) -> Self {
        match value {
            TransferKind::Internal => Self::Internal,
            TransferKind::External => Self::External,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxTransfer {
    #[serde(rename = "k")]
    kind: TxTransferKind,
    from: Pubkey,
    to: Pubkey,
    #[serde(rename = "marginAmount")]
    margin_amount: f64,
    symbol: Option<String>,
    #[serde(skip)]
    framed: bool,
}

impl Serialize for TxTransfer {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(if self.framed { 5 } else { 4 })?;
        tuple.serialize_element(&self.kind)?;
        tuple.serialize_element(&SdkPubkey(&self.from))?;
        tuple.serialize_element(&SdkPubkey(&self.to))?;
        tuple.serialize_element(&self.margin_amount)?;
        if self.framed {
            tuple.serialize_element(&self.symbol)?;
        }
        tuple.end()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct TxCreateMultisig {
    #[serde(with = "serde_pubkey_vec")]
    signers: Vec<Pubkey>,
    threshold: u32,
    time_lock_secs: u32,
    proposal_lifetime_secs: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxMultisigPropose {
    #[serde(with = "serde_pubkey", rename = "m")]
    multisig: Pubkey,
    #[serde(rename = "a")]
    actions: Vec<TxAction>,
    #[serde(rename = "l")]
    proposal_lifetime_secs: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxMultisigProposalRef {
    #[serde(with = "serde_pubkey", rename = "m")]
    multisig: Pubkey,
    #[serde(rename = "p")]
    proposal_id: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TxMultisigSigners(#[serde(with = "serde_pubkey_vec")] Vec<Pubkey>);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct TxUpdateMultisigPolicy {
    #[serde(with = "serde_pubkey", rename = "m")]
    multisig: Pubkey,
    signers: Option<TxMultisigSigners>,
    threshold: Option<u32>,
    time_lock_secs: Option<u32>,
    proposal_lifetime_secs: Option<u32>,
}

impl From<MultisigPolicyPatch> for TxUpdateMultisigPolicy {
    fn from(patch: MultisigPolicyPatch) -> Self {
        Self {
            multisig: patch.multisig,
            signers: patch.signers.map(TxMultisigSigners),
            threshold: patch.threshold,
            time_lock_secs: patch.time_lock_secs,
            proposal_lifetime_secs: patch.proposal_lifetime_secs,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxApproveCommissionFee {
    #[serde(with = "serde_pubkey", rename = "to")]
    to: Pubkey,
    #[serde(rename = "fee")]
    max_fee: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxRevokeCommissionFee {
    #[serde(with = "serde_pubkey", rename = "to")]
    to: Pubkey,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum TxAction {
    #[serde(rename(deserialize = "m"))]
    MarketOrder(TxMarketOrder),
    #[serde(rename(deserialize = "l"))]
    LimitOrder(TxLimitOrder),
    #[serde(rename(deserialize = "mod"))]
    ModifyOrder(TxModifyOrder),
    #[serde(rename(deserialize = "cx"))]
    Cancel(TxCancelOrder),
    #[serde(rename(deserialize = "cxa"))]
    CancelAll(TxCancelAll),
    #[serde(rename(deserialize = "st"))]
    Stop(TxStop),
    #[serde(rename(deserialize = "tp"))]
    TakeProfit(TxStop),
    #[serde(rename(deserialize = "rng"))]
    RangeOco(TxRangeOco),
    #[serde(rename(deserialize = "trig"))]
    TriggerBasket(TxTriggerBasket),
    #[serde(rename(deserialize = "trl"))]
    TrailingStop(TxTrailingStop),
    #[serde(rename(deserialize = "of"))]
    OnFill(TxOnFill),
    #[serde(rename(deserialize = "px"))]
    Price(TxPrice),
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    ReservedCorrs,
    #[serde(rename(deserialize = "o"))]
    PythOracle(TxPythOracle),
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    ReservedBeacon,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    ReservedJoin,
    #[serde(rename(deserialize = "faucet"))]
    Faucet(TxFaucet),
    #[serde(rename(deserialize = "agentWalletCreation"))]
    AgentWalletCreation(TxAgentWalletCreation),
    #[serde(rename(deserialize = "updateUserSettings"))]
    UpdateUserSettings(TxUpdateUserSettings),
    #[serde(rename(deserialize = "whitelistFaucet"))]
    WhitelistFaucet(TxWhitelistFaucet),
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved20,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved21,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved22,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved23,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved24,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved25,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved26,
    #[serde(rename = "createSubAccount")]
    CreateSubAccount(TxCreateSubAccount),
    #[serde(rename = "removeSubAccount")]
    RemoveSubAccount(TxRemoveSubAccount),
    #[serde(rename = "transfer")]
    Transfer(TxTransfer),
    #[serde(rename = "createMultisig")]
    CreateMultisig(TxCreateMultisig),
    #[serde(rename = "msp")]
    MultisigPropose(TxMultisigPropose),
    #[serde(rename = "msa")]
    MultisigApprove(TxMultisigProposalRef),
    #[serde(rename = "msr")]
    MultisigReject(TxMultisigProposalRef),
    #[serde(rename = "msc")]
    MultisigCancel(TxMultisigProposalRef),
    #[serde(rename = "mse")]
    MultisigExecute(TxMultisigProposalRef),
    #[serde(rename = "msu")]
    UpdateMultisigPolicy(TxUpdateMultisigPolicy),
    #[serde(rename = "renameSubAccount")]
    RenameSubAccount(TxRenameSubAccount),
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved38,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved39,
    #[serde(rename(deserialize = "abc"))]
    ApproveCommissionFee(TxApproveCommissionFee),
    #[serde(rename(deserialize = "rbc"))]
    RevokeCommissionFee(TxRevokeCommissionFee),
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved42,
    #[serde(rename = "liq")]
    UpdateLiquidatorConfig(LiquidatorConfig),
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved44,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved45,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved46,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved47,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved48,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved49,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved50,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved51,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved52,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved53,
    #[allow(dead_code)]
    #[serde(skip_deserializing)]
    Reserved54,
}

#[derive(Clone, Debug, Serialize)]
enum TxOrderHashAction {
    #[serde(rename = "m")]
    MarketOrder(TxOrderHashMarketOrder),
    #[serde(rename = "l")]
    LimitOrder(TxOrderHashLimitOrder),
}

#[inline]
fn nan_to_none(v: f64) -> Option<f64> {
    if v.is_nan() {
        None
    } else {
        Some(v)
    }
}

#[inline]
fn order_item_to_tx_action(item: &OrderItem) -> Result<TxAction> {
    match item {
        OrderItem::Order(order) => match order.order_type {
            OrderType::Limit { .. } if order.slippage.is_some() => Err(Error::InvalidOrder(
                "slippage is only supported on market orders".to_string(),
            )),
            OrderType::Limit { tif } => Ok(TxAction::LimitOrder(TxLimitOrder {
                symbol: order.symbol.clone(),
                is_buy: order.is_buy,
                price: order.price,
                size: order.size,
                tif,
                reduce_only: order.reduce_only,
                iso: order.iso,
                commission: order.commission.map(TxCommission::try_from).transpose()?,
                layout: SigningLayout::Legacy,
            })),
            OrderType::Trigger {
                is_market,
                trigger_px: _,
            } => {
                if !is_market {
                    return Err(Error::InvalidOrder(
                        "trigger orders are not supported by BULK API; use market".to_string(),
                    ));
                }
                Ok(TxAction::MarketOrder(TxMarketOrder {
                    symbol: order.symbol.clone(),
                    is_buy: order.is_buy,
                    size: order.size,
                    reduce_only: order.reduce_only,
                    iso: order.iso,
                    commission: order.commission.map(TxCommission::try_from).transpose()?,
                    slippage: order.slippage,
                    layout: SigningLayout::Legacy,
                }))
            }
        },
        OrderItem::Modify(modify) => {
            let fixed_amount = (modify.amount * SCALE).round();
            if !(1.0..u64::MAX as f64).contains(&fixed_amount) {
                return Err(Error::InvalidOrder(
                    "modify size must be positive and fit the SDK fixed-point range".into(),
                ));
            }
            Ok(TxAction::ModifyOrder(TxModifyOrder {
                order_id: modify.order_id,
                symbol: modify.symbol.clone(),
                fixed_amount: fixed_amount as u64,
            }))
        }
        OrderItem::Cancel(cancel) => Ok(TxAction::Cancel(TxCancelOrder {
            symbol: cancel.symbol.clone(),
            oid: cancel.order_id,
        })),
        OrderItem::CancelAll(cancel_all) => Ok(TxAction::CancelAll(TxCancelAll {
            symbols: cancel_all.symbols.clone(),
        })),
        OrderItem::Stop(stop) => Ok(TxAction::Stop(TxStop {
            symbol: stop.symbol.clone(),
            is_buy: stop.is_buy,
            size: stop.size,
            trigger_price: stop.trigger_price,
            limit_price: nan_to_none(stop.limit_price),
            iso: stop.iso,
            commission: stop.commission.map(TxCommission::try_from).transpose()?,
            slippage: stop.slippage,
        })),
        OrderItem::TakeProfit(tp) => Ok(TxAction::TakeProfit(TxStop {
            symbol: tp.symbol.clone(),
            is_buy: tp.is_buy,
            size: tp.size,
            trigger_price: tp.trigger_price,
            limit_price: nan_to_none(tp.limit_price),
            iso: tp.iso,
            commission: tp.commission.map(TxCommission::try_from).transpose()?,
            slippage: tp.slippage,
        })),
        OrderItem::RangeOco(rng) => Ok(TxAction::RangeOco(TxRangeOco {
            symbol: rng.symbol.clone(),
            is_buy: rng.is_buy,
            size: rng.size,
            collar_min: rng.collar_min,
            collar_max: rng.collar_max,
            limit_min: nan_to_none(rng.limit_min),
            limit_max: nan_to_none(rng.limit_max),
            iso: rng.iso,
            commission: rng.commission.map(TxCommission::try_from).transpose()?,
            sl_slippage: rng.sl_slippage,
            tp_slippage: rng.tp_slippage,
        })),
        OrderItem::TriggerBasket(trig) => {
            let actions: Result<Vec<TxAction>> =
                trig.actions.iter().map(order_item_to_tx_action).collect();
            Ok(TxAction::TriggerBasket(TxTriggerBasket {
                symbol: trig.symbol.clone(),
                is_buy: trig.is_buy,
                trigger_price: trig.trigger_price,
                actions: actions?,
            }))
        }
        OrderItem::OnFill(of) => {
            if !matches!(of.trigger.as_ref(), OrderItem::Order(_)) {
                return Err(Error::InvalidOrder(
                    "on-fill trigger must be a market or limit order".to_string(),
                ));
            }
            let trigger = Box::new(order_item_to_tx_action(&of.trigger)?);
            let actions: Result<Vec<TxAction>> =
                of.actions.iter().map(order_item_to_tx_action).collect();
            Ok(TxAction::OnFill(TxOnFill {
                trigger,
                actions: actions?,
            }))
        }
        OrderItem::TrailingStop(trl) => Ok(TxAction::TrailingStop(TxTrailingStop {
            symbol: trl.symbol.clone(),
            is_buy: trl.is_buy,
            size: trl.size,
            trail_bps: trl.trail_bps,
            step_bps: trl.step_bps,
            limit_price: trl.limit_price,
            iso: trl.iso,
            commission: trl.commission.map(TxCommission::try_from).transpose()?,
            slippage: trl.slippage,
        })),
    }
}

#[inline]
fn action_to_tx_actions(action: &Action) -> Result<Vec<TxAction>> {
    match action {
        Action::Order { orders } => orders.iter().map(order_item_to_tx_action).collect(),
        Action::Oracle { oracles } => oracles
            .iter()
            .map(|oracle| {
                if ![oracle.price, oracle.buy_volume, oracle.sell_volume]
                    .into_iter()
                    .all(f64::is_finite)
                {
                    return Err(Error::InvalidOrder(
                        "oracle price and volume must be finite".into(),
                    ));
                }
                Ok(TxAction::Price(TxPrice {
                    timestamp: oracle.timestamp,
                    asset: oracle.asset.clone(),
                    price: oracle.price,
                    buy_volume: oracle.buy_volume,
                    sell_volume: oracle.sell_volume,
                    framed: false,
                }))
            })
            .collect(),
        Action::PythOracle { oracles } => Ok(vec![TxAction::PythOracle(TxPythOracle {
            oracles: oracles
                .iter()
                .map(|oracle| TxPythPrice {
                    timestamp: oracle.timestamp,
                    id: oracle.feed_index,
                    px: oracle.price,
                    exponent: oracle.exponent,
                })
                .collect(),
        })]),
        Action::Faucet(faucet) => Ok(vec![TxAction::Faucet(TxFaucet {
            user: faucet.user,
            amount: faucet.amount,
        })]),
        Action::AgentWalletCreation(agent) => {
            Ok(vec![TxAction::AgentWalletCreation(TxAgentWalletCreation {
                agent: agent.agent,
                delete: agent.delete,
            })])
        }
        Action::UpdateUserSettings(settings) => {
            let mut max_leverage = BTreeMap::new();
            for (symbol, leverage) in &settings.max_leverage {
                max_leverage.insert(symbol.clone(), *leverage);
            }
            Ok(vec![TxAction::UpdateUserSettings(TxUpdateUserSettings {
                max_leverage,
            })])
        }
        Action::WhitelistFaucet(action) => Ok(vec![TxAction::WhitelistFaucet(TxWhitelistFaucet {
            target: action.target,
            whitelist: action.whitelist,
        })]),
        Action::CreateSubAccount(action) => {
            Ok(vec![TxAction::CreateSubAccount(TxCreateSubAccount {
                name: action.name.clone(),
                margin_amount: action.margin_amount,
            })])
        }
        Action::RemoveSubAccount(action) => {
            Ok(vec![TxAction::RemoveSubAccount(TxRemoveSubAccount {
                to_remove: action.to_remove,
            })])
        }
        Action::RenameSubAccount(action) => {
            Ok(vec![TxAction::RenameSubAccount(TxRenameSubAccount {
                account: action.account,
                name: action.name.clone(),
            })])
        }
        Action::Transfer(transfer) => Ok(vec![TxAction::Transfer(TxTransfer {
            kind: TxTransferKind::from(transfer.kind),
            from: transfer.from,
            to: transfer.to,
            margin_amount: transfer.margin_amount,
            symbol: transfer.symbol.clone(),
            framed: false,
        })]),
        Action::Withdraw(_) | Action::WithdrawLockRecover(_) => Err(Error::LegacyWithdrawal),
        Action::CreateMultisig(action) => Ok(vec![TxAction::CreateMultisig(TxCreateMultisig {
            signers: action.signers.clone(),
            threshold: action.threshold,
            time_lock_secs: action.time_lock_secs,
            proposal_lifetime_secs: action.proposal_lifetime_secs,
        })]),
        Action::MultisigPropose(action) => {
            let mut actions = Vec::new();
            for inner in &action.actions {
                actions.extend(action_to_tx_actions(inner)?);
            }
            Ok(vec![TxAction::MultisigPropose(TxMultisigPropose {
                multisig: action.multisig,
                actions,
                proposal_lifetime_secs: action.proposal_lifetime_secs,
            })])
        }
        Action::MultisigApprove(action) => {
            Ok(vec![TxAction::MultisigApprove(TxMultisigProposalRef {
                multisig: action.multisig,
                proposal_id: action.proposal_id,
            })])
        }
        Action::MultisigReject(action) => {
            Ok(vec![TxAction::MultisigReject(TxMultisigProposalRef {
                multisig: action.multisig,
                proposal_id: action.proposal_id,
            })])
        }
        Action::MultisigCancel(action) => {
            Ok(vec![TxAction::MultisigCancel(TxMultisigProposalRef {
                multisig: action.multisig,
                proposal_id: action.proposal_id,
            })])
        }
        Action::MultisigExecute(action) => {
            Ok(vec![TxAction::MultisigExecute(TxMultisigProposalRef {
                multisig: action.multisig,
                proposal_id: action.proposal_id,
            })])
        }
        Action::UpdateMultisigPolicy(action) => Ok(vec![TxAction::UpdateMultisigPolicy(
            MultisigPolicyPatch::from(action).into(),
        )]),
        Action::MultisigPolicyPatch(action) => {
            Ok(vec![TxAction::UpdateMultisigPolicy(action.clone().into())])
        }
        Action::ApproveCommissionFee(action) => {
            if action.max_fee == 0 || action.max_fee > MAX_COMMISSION_FEE_BPS {
                return Err(Error::InvalidOrder(
                    "builder-code fee must be 1..=15 bps".to_string(),
                ));
            }
            Ok(vec![TxAction::ApproveCommissionFee(
                TxApproveCommissionFee {
                    to: action.to,
                    max_fee: action.max_fee,
                },
            )])
        }
        Action::RevokeCommissionFee(action) => {
            Ok(vec![TxAction::RevokeCommissionFee(TxRevokeCommissionFee {
                to: action.to,
            })])
        }
        Action::UpdateLiquidatorConfig(config) => {
            Ok(vec![TxAction::UpdateLiquidatorConfig(config.clone())])
        }
    }
}

#[inline]
fn serialize_into_buffer<T: Serialize>(value: &T, buffer: &mut Vec<u8>) -> Result<()> {
    buffer.clear();
    bincode::serialize_into(&mut *buffer, value)
        .map_err(|e| Error::SerializationError(e.to_string()))
}

#[inline]
pub(crate) fn serialize_for_sdk_signing(
    action: &Action,
    signature_domain: SignatureDomain,
    nonce: u64,
    account: &Pubkey,
    out: &mut Vec<u8>,
) -> Result<()> {
    serialize_actions_for_sdk_signing(
        std::slice::from_ref(action),
        signature_domain,
        nonce,
        account,
        out,
    )
}

/// Serialize an ordered top-level action batch for SDK-compatible signing.
pub(crate) fn serialize_actions_for_sdk_signing(
    actions: &[Action],
    signature_domain: SignatureDomain,
    nonce: u64,
    account: &Pubkey,
    out: &mut Vec<u8>,
) -> Result<()> {
    let mut tx_actions = Vec::new();
    for action in actions {
        tx_actions.extend(action_to_tx_actions(action)?);
    }
    serialize_tx_actions_for_sdk_signing(&mut tx_actions, signature_domain, nonce, account, out)
}

/// Reconstruct SDK signing bytes from the compact action JSON returned by preparation.
pub(crate) fn serialize_prepared_actions(
    actions: &[serde_json::Value],
    signature_domain: SignatureDomain,
    nonce: u64,
    account: &Pubkey,
) -> Result<Vec<u8>> {
    let mut actions = actions
        .iter()
        .map(TxAction::deserialize)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| Error::SigningFailed(format!("invalid prepared action: {error}")))?;
    let mut out = Vec::new();
    serialize_tx_actions_for_sdk_signing(&mut actions, signature_domain, nonce, account, &mut out)?;
    Ok(out)
}

fn serialize_tx_actions_for_sdk_signing(
    actions: &mut [TxAction],
    signature_domain: SignatureDomain,
    nonce: u64,
    account: &Pubkey,
    out: &mut Vec<u8>,
) -> Result<()> {
    if actions.is_empty() {
        return Err(Error::EmptyOrders);
    }

    let layout = required_layout(actions);
    for action in actions.iter_mut() {
        apply_layout(action, layout)?;
    }
    out.clear();
    out.extend_from_slice(layout.prefix());
    bincode::serialize_into(&mut *out, actions)
        .map_err(|e| Error::SerializationError(e.to_string()))?;
    out.extend_from_slice(&nonce.to_le_bytes());
    out.extend_from_slice(account.as_bytes());
    out.push(signature_domain as u8);
    Ok(())
}

fn required_layout(actions: &[TxAction]) -> SigningLayout {
    use SigningLayout::*;
    let mut layout = Legacy;
    for action in actions {
        layout = layout.max(match action {
            TxAction::TriggerBasket(trigger) => required_layout(&trigger.actions),
            TxAction::OnFill(on_fill) => required_layout(std::slice::from_ref(&*on_fill.trigger))
                .max(required_layout(&on_fill.actions)),
            TxAction::MultisigPropose(proposal) => required_layout(&proposal.actions),
            TxAction::Transfer(transfer) if transfer.symbol.is_some() => Framed,
            TxAction::Price(price)
                if price.buy_volume.to_bits() != 0 || price.sell_volume.to_bits() != 0 =>
            {
                Framed
            }
            TxAction::UpdateLiquidatorConfig(_) => LiquidatorConfig,
            TxAction::Stop(_)
            | TxAction::TakeProfit(_)
            | TxAction::RangeOco(_)
            | TxAction::TrailingStop(_) => Conditional,
            TxAction::MarketOrder(order) if order.commission.is_some() => BuilderCodes,
            TxAction::LimitOrder(order) if order.commission.is_some() => BuilderCodes,
            TxAction::MarketOrder(order) if order.slippage.is_some() => Slippage,
            _ => Legacy,
        });
        if layout == Framed {
            break;
        }
    }
    layout
}

fn apply_layout(action: &mut TxAction, layout: SigningLayout) -> Result<()> {
    match action {
        TxAction::MarketOrder(order) => order.layout = layout,
        TxAction::LimitOrder(order) => order.layout = layout,
        TxAction::Transfer(transfer) => transfer.framed = layout == SigningLayout::Framed,
        TxAction::Price(price) => price.framed = layout == SigningLayout::Framed,
        TxAction::TriggerBasket(trigger) => {
            for action in &mut trigger.actions {
                apply_layout(action, layout)?;
            }
        }
        TxAction::OnFill(on_fill) => {
            apply_layout(&mut on_fill.trigger, layout)?;
            for action in &mut on_fill.actions {
                apply_layout(action, layout)?;
            }
        }
        TxAction::MultisigPropose(proposal) => {
            // Legacy proposals use the old persisted order layout for all descendants.
            let layout = layout.max(SigningLayout::LegacyEmbedded);
            for action in &mut proposal.actions {
                apply_layout(action, layout)?;
            }
        }
        TxAction::Cancel(cancel) if cancel.symbol == "*" => {
            return Err(Error::InvalidOrder(
                "cancel requires a market symbol".into(),
            ));
        }
        TxAction::CancelAll(cancel) if cancel.symbols.iter().any(|symbol| symbol == "*") => {
            return Err(Error::InvalidOrder(
                "cancel-all uses an empty symbol list for all markets".into(),
            ));
        }
        _ => {}
    }
    Ok(())
}

#[inline]
fn order_item_to_order_hash_action(item: &OrderItem) -> Result<Option<TxOrderHashAction>> {
    match item {
        OrderItem::Order(order) => match order.order_type {
            OrderType::Limit { tif } => {
                Ok(Some(TxOrderHashAction::LimitOrder(TxOrderHashLimitOrder {
                    symbol: order.symbol.clone(),
                    is_buy: order.is_buy,
                    price: order.price,
                    size: order.size,
                    tif,
                    reduce_only: order.reduce_only,
                    iso: order.iso,
                })))
            }
            OrderType::Trigger {
                is_market,
                trigger_px: _,
            } => {
                if !is_market {
                    return Err(Error::InvalidOrder(
                        "trigger orders are not supported by BULK API; use market".to_string(),
                    ));
                }
                Ok(Some(TxOrderHashAction::MarketOrder(
                    TxOrderHashMarketOrder {
                        symbol: order.symbol.clone(),
                        is_buy: order.is_buy,
                        size: order.size,
                        reduce_only: order.reduce_only,
                        iso: order.iso,
                        slippage: order.slippage,
                    },
                )))
            }
        },
        _ => Ok(None),
    }
}

#[inline]
pub(crate) fn compute_order_item_id_with_seqno(
    item: &OrderItem,
    seqno: u32,
    nonce: u64,
    account: &Pubkey,
    scratch: &mut Vec<u8>,
) -> Option<Hash> {
    let action = order_item_to_order_hash_action(item).ok()??;

    serialize_into_buffer(&action, scratch).ok()?;

    let mut hasher = Sha256::new();
    hasher.update(seqno.to_le_bytes());
    hasher.update(&*scratch);
    hasher.update(account.as_bytes());
    hasher.update(nonce.to_le_bytes());
    let hash: [u8; 32] = hasher.finalize().into();
    Some(Hash::from_bytes(hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modify_rejects_sizes_outside_the_sdk_fixed_point_range() {
        let account = Pubkey::from_bytes([1; 32]);
        let order_id = Hash::from_bytes([9; 32]);
        for amount in [
            0.0,
            -1.0,
            1e-10,
            f64::NAN,
            f64::INFINITY,
            u64::MAX as f64 / SCALE,
        ] {
            let action = Action::Order {
                orders: vec![Modify::new(order_id, "BTC-USD", amount).into()],
            };
            assert!(
                matches!(
                    serialize_for_sdk_signing(
                        &action,
                        SignatureDomain::Devnet,
                        42,
                        &account,
                        &mut Vec::new()
                    ),
                    Err(Error::InvalidOrder(_))
                ),
                "amount {amount} must fail"
            );
        }
    }

    #[test]
    fn only_iso_transfers_require_framing_and_bind_the_symbol() {
        let account = Pubkey::from_bytes([0xa5; 32]);
        let recipient = Pubkey::from_bytes([0xb6; 32]);
        let nonce = 42;
        let plain = Action::Transfer(Transfer::internal(account, recipient, 10.0));
        let iso = Action::Transfer(Transfer::internal_iso(account, recipient, 10.0, "BTC-USD"));

        let mut plain_bytes = Vec::new();
        let mut iso_bytes = Vec::new();
        serialize_for_sdk_signing(
            &plain,
            SignatureDomain::Devnet,
            nonce,
            &account,
            &mut plain_bytes,
        )
        .unwrap();
        serialize_for_sdk_signing(
            &iso,
            SignatureDomain::Devnet,
            nonce,
            &account,
            &mut iso_bytes,
        )
        .unwrap();

        assert!(plain_bytes.starts_with(&1u64.to_le_bytes()));
        assert!(iso_bytes.starts_with(SCHEMA_6_PREFIX));
        assert_ne!(plain_bytes, iso_bytes);
        let expected_added_bytes = SCHEMA_6_PREFIX.len() + 1 + 8 + "BTC-USD".len();
        assert_eq!(iso_bytes.len(), plain_bytes.len() + expected_added_bytes);
        assert_eq!(iso_bytes[iso_bytes.len() - 41 - 1 - 8 - "BTC-USD".len()], 1);
    }

    #[test]
    fn negative_zero_oracle_volume_selects_framed_signing_for_the_whole_batch() {
        let account = Pubkey::from_bytes([0; 32]);
        let price = |buy_volume| Action::Oracle {
            oracles: vec![OraclePrice {
                timestamp: 3,
                asset: "BTC-USD".into(),
                price: 100.0,
                buy_volume,
                sell_volume: 0.0,
            }],
        };
        let transfer = Action::Transfer(Transfer::internal(
            Pubkey::from_bytes([1; 32]),
            account,
            10.0,
        ));
        let prepare = |buy_volume| {
            crate::prepare_actions(
                vec![price(buy_volume), transfer.clone()],
                SignatureDomain::Devnet,
                &account,
                None,
                Some(42),
            )
            .unwrap()
        };
        let legacy = prepare(0.0);
        assert!(legacy.actions[0]["px"].get("bv").is_none());
        assert!(legacy.message_bytes.starts_with(&2u64.to_le_bytes()));

        let framed = prepare(-0.0);
        let wallet =
            crate::prepare_wallet_message(framed, crate::WalletSignatureMode::Raw).unwrap();
        assert!(wallet.prepared.actions[0]["px"]["bv"]
            .as_f64()
            .unwrap()
            .is_sign_negative());
        // SDK V12 f538cc1d frames both actions and includes the plain transfer's symbol option.
        assert_eq!(
            hex::encode(wallet.message_bytes),
            concat!(
                "ffffffffffffffff62756c6b2d616374696f6e730602000000000000000b00000003000000000000",
                "0007000000000000004254432d555344000000000000594000000000000000800000000000000000",
                "1d000000000000000101010101010101010101010101010101010101010101010101010101010101",
                "00000000000000000000000000000000000000000000000000000000000000000000000000002440",
                "002a0000000000000000000000000000000000000000000000000000000000000000000000000000",
                "0003"
            )
        );
    }

    #[test]
    fn cancels_require_market_symbols_or_an_empty_cancel_all_list() {
        let account = Pubkey::from_bytes([1; 32]);
        let prepare =
            |item| crate::prepare_message(item, SignatureDomain::Devnet, &account, None, Some(42));
        assert!(matches!(
            prepare(Cancel::new("*", Hash::from_bytes([9; 32])).into()),
            Err(Error::InvalidOrder(_))
        ));
        assert!(matches!(
            prepare(CancelAll::for_symbols(vec!["BTC-USD".into(), "*".into()]).into()),
            Err(Error::InvalidOrder(_))
        ));
        assert_eq!(
            prepare(CancelAll::all().into()).unwrap().actions,
            vec![serde_json::json!({"cxa":{"c":[]}})]
        );
    }

    #[test]
    fn sdk_signable_bytes_end_with_the_selected_network_domain() {
        let account = Pubkey::from_bytes([0xa5; 32]);
        let action = Action::Faucet(Faucet::new(account));
        let mut canonical_without_domain =
            bincode::serialize(&action_to_tx_actions(&action).unwrap()).unwrap();
        canonical_without_domain.extend_from_slice(&7u64.to_le_bytes());
        canonical_without_domain.extend_from_slice(account.as_bytes());
        let mut actual = Vec::with_capacity(128);

        for (domain, byte) in [
            (SignatureDomain::Mainnet, 1),
            (SignatureDomain::Testnet, 2),
            (SignatureDomain::Devnet, 3),
        ] {
            serialize_for_sdk_signing(&action, domain, 7, &account, &mut actual).unwrap();
            assert_eq!(
                &actual[..canonical_without_domain.len()],
                canonical_without_domain
            );
            assert_eq!(actual.len(), canonical_without_domain.len() + 1);
            assert_eq!(actual.last(), Some(&byte));
        }
    }

    #[test]
    fn market_order_slippage_is_optional_and_changes_signed_bytes() {
        let account = Pubkey::from_bytes([0x5a; 32]);
        let nonce = 42;
        let without_slippage = Action::Order {
            orders: vec![Order::market("BTC-USD", true, 0.25).into()],
        };
        let with_slippage = Action::Order {
            orders: vec![Order::market("BTC-USD", true, 0.25)
                .with_slippage(25.5)
                .into()],
        };

        let without_json =
            serde_json::to_string(&action_to_tx_actions(&without_slippage).unwrap()).unwrap();
        let with_json =
            serde_json::to_string(&action_to_tx_actions(&with_slippage).unwrap()).unwrap();
        assert!(!without_json.contains("slippage"));
        assert!(with_json.contains("\"slippage\":\"25.5\""));

        let mut without_bytes = Vec::new();
        let mut with_bytes = Vec::new();
        serialize_for_sdk_signing(
            &without_slippage,
            SignatureDomain::Devnet,
            nonce,
            &account,
            &mut without_bytes,
        )
        .unwrap();
        serialize_for_sdk_signing(
            &with_slippage,
            SignatureDomain::Devnet,
            nonce,
            &account,
            &mut with_bytes,
        )
        .unwrap();
        assert_ne!(without_bytes, with_bytes);
        assert!(with_bytes.starts_with(SigningLayout::Slippage.prefix()));
        assert_eq!(
            with_bytes.len(),
            without_bytes.len() + SigningLayout::Slippage.prefix().len() + 2 + 8
        );
    }

    fn first_action_discriminant(action: &Action) -> u32 {
        let mut out = Vec::with_capacity(128);
        serialize_for_sdk_signing(
            action,
            SignatureDomain::Devnet,
            7,
            &Pubkey::from_bytes([1u8; 32]),
            &mut out,
        )
        .unwrap();
        let offset = required_layout(&action_to_tx_actions(action).unwrap())
            .prefix()
            .len()
            + 8;
        u32::from_le_bytes(out[offset..offset + 4].try_into().unwrap())
    }

    fn make_liq_config() -> LiquidatorConfig {
        let inst = |symbol: &str, max_exposure: f64| LiquidatorInstrumentConfig {
            symbol: symbol.to_string(),
            max_exposure,
            reserve: 50.0,
            rfactor: 0.25,
            volume_percent: 5.0,
            volume_min: 1.0,
            volume_rampup: 0,
            max_sweep_bps: 100.0,
            max_adl_notional: 0.0,
            max_adl_percent: 0.0,
            ..Default::default()
        };
        LiquidatorConfig {
            price_to_sweep: true,
            ..LiquidatorConfig::new(15e6, 0.5, 0.0, 0.25, 2.0)
        }
        .with_instrument(LiquidatorInstrumentConfig {
            execution_mode: LiquidatorExecutionMode::Dump,
            dump_retry_secs: 90,
            apply_reserve: true,
            ..inst("BTC-USD", 10e6)
        })
        .with_instrument(inst("ETH-USD", 5e6))
    }

    #[test]
    fn on_fill_limit_trigger_with_nested_market_order_golden_vector() {
        let trigger: OrderItem =
            Order::limit("BTC-USD", true, 100_000.0, 0.1, TimeInForce::Gtc).into();
        let consequent: OrderItem = Order::market("ETH-USD", false, 1.25).into();
        let action = Action::Order {
            orders: vec![OrderItem::OnFill(OnFill {
                trigger: Box::new(trigger.clone()),
                actions: vec![consequent.clone()],
            })],
        };
        let account = Pubkey::from_bytes([7u8; 32]);
        let nonce = 1_234_567_890;
        let mut actual = Vec::new();
        serialize_for_sdk_signing(
            &action,
            SignatureDomain::Devnet,
            nonce,
            &account,
            &mut actual,
        )
        .unwrap();

        let expected = hex::decode(
            "01000000000000000a0000000100000007000000000000004254432d5553440100a0724e18090000809698000000000000000000000001000000000000000000000007000000000000004554482d5553440040597307000000000000d202964900000000070707070707070707070707070707070707070707070707070707070707070703",
        )
        .unwrap();

        assert_eq!(actual, expected);
        let mut prepared_trigger = Vec::new();
        let mut prepared_consequent = Vec::new();
        serialize_for_sdk_signing(
            &Action::Order {
                orders: vec![trigger],
            },
            SignatureDomain::Devnet,
            nonce,
            &account,
            &mut prepared_trigger,
        )
        .unwrap();
        serialize_for_sdk_signing(
            &Action::Order {
                orders: vec![consequent],
            },
            SignatureDomain::Devnet,
            nonce,
            &account,
            &mut prepared_consequent,
        )
        .unwrap();
        let trigger_action_end = prepared_trigger.len() - 41;
        let consequent_action_end = prepared_consequent.len() - 41;
        let mut bulkx_reference = Vec::new();
        bulkx_reference.extend_from_slice(&1u64.to_le_bytes());
        bulkx_reference.extend_from_slice(&10u32.to_le_bytes());
        bulkx_reference.extend_from_slice(&prepared_trigger[8..trigger_action_end]);
        bulkx_reference.extend_from_slice(&1u64.to_le_bytes());
        bulkx_reference.extend_from_slice(&prepared_consequent[8..consequent_action_end]);
        bulkx_reference.extend_from_slice(&prepared_trigger[trigger_action_end..]);

        assert_eq!(actual, bulkx_reference);
    }

    #[test]
    fn on_fill_rejects_non_order_trigger_before_signing() {
        let action = Action::Order {
            orders: vec![OrderItem::OnFill(OnFill {
                trigger: Box::new(OrderItem::Stop(Stop {
                    symbol: "BTC-USD".to_string(),
                    is_buy: false,
                    size: 0.1,
                    trigger_price: 90_000.0,
                    limit_price: f64::NAN,
                    iso: false,
                    commission: None,
                    slippage: None,
                })),
                actions: vec![Order::market("BTC-USD", false, 0.1).into()],
            })],
        };
        let mut actual = Vec::new();

        assert!(matches!(
            serialize_for_sdk_signing(
                &action,
                SignatureDomain::Devnet,
                1_234_567_890,
                &Pubkey::from_bytes([7u8; 32]),
                &mut actual,
            ),
            Err(Error::InvalidOrder(message))
                if message == "on-fill trigger must be a market or limit order"
        ));
    }

    #[test]
    fn liquidator_config_discriminant_and_layout_match_sdk() {
        let action = Action::UpdateLiquidatorConfig(make_liq_config());
        assert_eq!(first_action_discriminant(&action), 43);

        let account = Pubkey::from_base58("4zvwRjXUKGfvwnParsHAS3HuSVzV5cA4McphgmoCtajS").unwrap();
        let mut out = Vec::new();
        serialize_for_sdk_signing(&action, SignatureDomain::Devnet, 42, &account, &mut out)
            .unwrap();

        let out = out
            .strip_prefix(SigningLayout::LiquidatorConfig.prefix())
            .unwrap();
        assert_eq!(out.len(), 302);

        let f64_at = |o: usize| f64::from_le_bytes(out[o..o + 8].try_into().unwrap());
        let u64_at = |o: usize| u64::from_le_bytes(out[o..o + 8].try_into().unwrap());

        assert_eq!(u64_at(0), 1);
        assert_eq!(f64_at(12), 15e6);
        assert_eq!(f64_at(20), 0.5);
        assert_eq!(f64_at(28), 0.0);
        assert_eq!(f64_at(36), 0.25);
        assert_eq!(f64_at(44), 2.0);
        assert_eq!(out[52], 1);
        assert_eq!(u64_at(53), 2);

        assert_eq!(u64_at(61), 7);
        assert_eq!(&out[69..76], b"BTC-USD");
        assert_eq!(u32::from_le_bytes(out[76..80].try_into().unwrap()), 2);
        assert_eq!(u64_at(80), 90);
        assert_eq!(f64_at(88), 10e6);
        assert_eq!(f64_at(96), 50.0);
        assert_eq!(f64_at(104), 0.25);
        assert_eq!(f64_at(112), 5.0);
        assert_eq!(f64_at(120), 1.0);
        assert_eq!(u64_at(128), 0);
        assert_eq!(f64_at(136), 100.0);
        assert_eq!(f64_at(144), 0.0);
        assert_eq!(f64_at(152), 0.0);
        assert_eq!(out[160], 1);

        assert_eq!(&out[169..176], b"ETH-USD");
        assert_eq!(u32::from_le_bytes(out[176..180].try_into().unwrap()), 0);
        assert_eq!(u64_at(180), 60);
        assert_eq!(f64_at(188), 5e6);
        assert_eq!(out[260], 0);

        assert_eq!(u64_at(261), 42);
        assert_eq!(&out[269..301], account.as_bytes());
        assert_eq!(out[301], SignatureDomain::Devnet as u8);
    }

    #[test]
    fn liquidator_config_signs_to_the_sdk_reference_signature() {
        let keypair = crate::Keypair::from_secret_key(&[0u8; 32]).unwrap();
        assert_eq!(
            keypair.pubkey().to_base58(),
            "4zvwRjXUKGfvwnParsHAS3HuSVzV5cA4McphgmoCtajS"
        );

        let mut signer = crate::Signer::new(keypair, SignatureDomain::Devnet);
        let signed = signer
            .sign_update_liquidator_config(make_liq_config(), Some(42))
            .unwrap();

        assert_eq!(
            signed.signature,
            "3ZC9jyza1ERQ3eC2hSzVMrFMqgrkjWHb5KaXrwQ8TPJL1UZa3t4VzU1ZSYGpXc9rKaCSw7qEKLFD3PiXti1gYPDt"
        );
    }

    #[test]
    fn liquidator_instruments_serialize_in_sorted_symbol_order() {
        let account = Pubkey::from_bytes([9u8; 32]);
        let serialize = |config: LiquidatorConfig| {
            let mut out = Vec::new();
            let action = Action::UpdateLiquidatorConfig(config);
            serialize_for_sdk_signing(&action, SignatureDomain::Devnet, 42, &account, &mut out)
                .unwrap();
            out
        };

        let mut reversed = make_liq_config();
        reversed.instruments.reverse();
        assert_eq!(serialize(reversed), serialize(make_liq_config()));
    }

    #[test]
    fn commission_action_discriminants_match_sdk() {
        let recipient = Pubkey::from_bytes([2u8; 32]);

        assert_eq!(
            first_action_discriminant(&Action::ApproveCommissionFee(ApproveCommissionFee {
                to: recipient,
                max_fee: 5,
            })),
            40
        );
        assert_eq!(
            first_action_discriminant(&Action::RevokeCommissionFee(RevokeCommissionFee {
                to: recipient,
            })),
            41
        );
    }

    #[test]
    fn builder_code_selects_schema_three_and_preserves_order_hash() {
        let account = Pubkey::from_bytes([3u8; 32]);
        let recipient = Pubkey::from_bytes([4u8; 32]);
        let plain = OrderItem::Order(Order::limit(
            "BTC-USD",
            true,
            100000.0,
            0.1,
            TimeInForce::Gtc,
        ));
        let commissioned = OrderItem::Order(
            Order::limit("BTC-USD", true, 100000.0, 0.1, TimeInForce::Gtc)
                .with_commission(recipient, 5)
                .unwrap(),
        );
        let mut plain_bytes = Vec::with_capacity(256);
        let mut commissioned_bytes = Vec::with_capacity(256);
        let mut scratch = Vec::with_capacity(96);

        serialize_for_sdk_signing(
            &Action::Order {
                orders: vec![plain.clone()],
            },
            SignatureDomain::Devnet,
            9,
            &account,
            &mut plain_bytes,
        )
        .unwrap();
        serialize_for_sdk_signing(
            &Action::Order {
                orders: vec![commissioned.clone()],
            },
            SignatureDomain::Devnet,
            9,
            &account,
            &mut commissioned_bytes,
        )
        .unwrap();

        assert_ne!(plain_bytes, commissioned_bytes);
        assert!(commissioned_bytes.starts_with(SigningLayout::BuilderCodes.prefix()));
        assert_eq!(
            compute_order_item_id_with_seqno(&plain, 0, 9, &account, &mut scratch),
            compute_order_item_id_with_seqno(&commissioned, 0, 9, &account, &mut scratch)
        );
    }

    #[test]
    fn conditional_builder_code_uses_schema_four_and_binds_the_conditional() {
        let account = Pubkey::from_bytes([3u8; 32]);
        let recipient = Pubkey::from_bytes([4u8; 32]);
        let plain = Stop {
            symbol: "BTC-USD".to_string(),
            is_buy: false,
            size: 0.1,
            trigger_price: 90_000.0,
            limit_price: f64::NAN,
            iso: false,
            commission: None,
            slippage: None,
        };
        let mut commissioned = plain.clone();
        commissioned.commission = Some(Commission::new(recipient, 5).unwrap());
        let action = |stop| Action::Order {
            orders: vec![OrderItem::Stop(stop)],
        };
        let mut plain_bytes = Vec::new();
        let mut builder_bytes = Vec::new();
        serialize_for_sdk_signing(
            &action(plain),
            SignatureDomain::Devnet,
            9,
            &account,
            &mut plain_bytes,
        )
        .unwrap();
        serialize_for_sdk_signing(
            &action(commissioned),
            SignatureDomain::Devnet,
            9,
            &account,
            &mut builder_bytes,
        )
        .unwrap();
        assert!(plain_bytes.starts_with(SigningLayout::Conditional.prefix()));
        assert!(builder_bytes.starts_with(SigningLayout::Conditional.prefix()));
        assert_ne!(plain_bytes, builder_bytes);
    }
}
