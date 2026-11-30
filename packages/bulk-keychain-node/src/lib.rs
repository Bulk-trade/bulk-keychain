//! Native Node.js bindings for BULK transaction signing
//!
//! This module provides high-performance native bindings using NAPI-RS.
//! It's significantly faster than pure JavaScript or WASM implementations.

use bulk_keychain::{
    prepare_agent_wallet, prepare_all,
    prepare_approve_commission_fee as core_prepare_approve_commission_fee,
    prepare_create_sub_account, prepare_faucet, prepare_group, prepare_message,
    prepare_remove_sub_account, prepare_rename_sub_account,
    prepare_revoke_commission_fee as core_prepare_revoke_commission_fee, prepare_transfer,
    prepare_update_liquidator_config as core_prepare_update_liquidator_config, Cancel, CancelAll,
    Commission, CreateSubAccount, Hash, Keypair, LiquidatorConfig, LiquidatorInstrumentConfig,
    Modify, NonceManager, NonceStrategy, OnFill, OraclePrice, Order, OrderItem, OrderType,
    PreparedMessage, Pubkey, PythOraclePrice, RangeOco, RenameSubAccount, SignatureDomain, Signer,
    Stop, TakeProfit, TimeInForce, TrailingStop, Transfer, TransferKind, TriggerBasket,
    UserSettings,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use serde::Deserialize;

#[inline]
fn parse_signature_domain(value: &str) -> Result<SignatureDomain> {
    value
        .parse()
        .map_err(|error: bulk_keychain::Error| Error::from_reason(error.to_string()))
}

#[inline]
fn parse_optional_nonce(value: Option<String>) -> Result<Option<u64>> {
    value
        .as_deref()
        .map(bulk_keychain::parse_nonce_decimal)
        .transpose()
        .map_err(|error| Error::from_reason(error.to_string()))
}

#[inline]
fn parse_builder_code(value: Option<BuilderCodeInput>) -> Result<Option<Commission>> {
    value
        .map(|builder| {
            Commission::new(
                Pubkey::from_base58(&builder.to)
                    .map_err(|e| Error::from_reason(format!("Invalid builderCode.to: {e}")))?,
                u8::try_from(builder.fee)
                    .map_err(|_| Error::from_reason("builderCode.fee must be 1..=15"))?,
            )
            .map_err(|e| Error::from_reason(e.to_string()))
        })
        .transpose()
}

#[inline]
fn parse_nonce(value: &str) -> Result<u64> {
    bulk_keychain::parse_nonce_decimal(value).map_err(|error| Error::from_reason(error.to_string()))
}

// ============================================================================
// Keypair
// ============================================================================

/// Ed25519 keypair for signing transactions
#[napi]
pub struct NativeKeypair {
    inner: Keypair,
}

#[napi]
impl NativeKeypair {
    /// Import a base58 key or Uint8Array (32/64 bytes); omitted key generates a random keypair.
    #[napi(constructor, ts_args_type = "key?: string | Uint8Array")]
    pub fn new(key: Either3<Undefined, String, Uint8Array>) -> Result<Self> {
        let inner =
            match key {
                Either3::A(()) => Keypair::generate(),
                Either3::B(key) => Keypair::from_base58(&key)
                    .map_err(|error| Error::from_reason(error.to_string()))?,
                Either3::C(key) => Keypair::from_bytes(&key)
                    .map_err(|error| Error::from_reason(error.to_string()))?,
            };
        Ok(Self { inner })
    }

    /// Create from base58-encoded secret key or full keypair
    #[napi(factory)]
    pub fn from_base58(s: String) -> Result<Self> {
        let inner = Keypair::from_base58(&s).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Create from raw bytes (32-byte secret or 64-byte full keypair)
    #[napi(factory)]
    pub fn from_bytes(bytes: Buffer) -> Result<Self> {
        let inner = Keypair::from_bytes(&bytes).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Get the public key as base58 string
    #[napi(getter)]
    pub fn pubkey(&self) -> String {
        self.inner.pubkey().to_base58()
    }

    /// Get the full keypair as base58 (64 bytes)
    #[napi]
    pub fn to_base58(&self) -> String {
        self.inner.to_base58()
    }

    /// Get the full keypair as bytes (64 bytes)
    #[napi]
    pub fn to_bytes(&self) -> Buffer {
        Buffer::from(self.inner.to_bytes().to_vec())
    }

    /// Get the secret key as bytes (32 bytes)
    #[napi]
    pub fn secret_key(&self) -> Buffer {
        Buffer::from(self.inner.secret_key().to_vec())
    }

    /// Clone the keypair
    #[napi]
    pub fn clone_keypair(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl Default for NativeKeypair {
    fn default() -> Self {
        Self {
            inner: Keypair::generate(),
        }
    }
}

// ============================================================================
// Signer
// ============================================================================

/// High-performance transaction signer
#[napi]
pub struct NativeSigner {
    inner: Signer,
}

#[napi]
impl NativeSigner {
    /// Create a new signer from a keypair
    #[napi(constructor)]
    pub fn new(keypair: &NativeKeypair, signature_domain: String) -> Result<Self> {
        Ok(Self {
            inner: Signer::new(
                keypair.inner.clone(),
                parse_signature_domain(&signature_domain)?,
            ),
        })
    }

    /// Create a signer from base58-encoded secret key
    #[napi(factory)]
    pub fn from_base58(s: String, signature_domain: String) -> Result<Self> {
        let keypair = Keypair::from_base58(&s).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Signer::new(keypair, parse_signature_domain(&signature_domain)?),
        })
    }

    /// Create a signer with nonce management
    #[napi(factory)]
    pub fn with_nonce_manager(
        keypair: &NativeKeypair,
        strategy: String,
        signature_domain: String,
    ) -> Result<Self> {
        let nonce_strategy = match strategy.as_str() {
            "timestamp" => NonceStrategy::Timestamp,
            "counter" => NonceStrategy::Counter,
            "highFrequency" => NonceStrategy::TimestampWithCounter,
            _ => {
                return Err(Error::from_reason(
                    "Invalid nonce strategy. Use 'timestamp', 'counter', or 'highFrequency'",
                ))
            }
        };
        let nonce_manager = NonceManager::new(nonce_strategy);
        Ok(Self {
            inner: Signer::with_nonce_manager(
                keypair.inner.clone(),
                parse_signature_domain(&signature_domain)?,
                nonce_manager,
            ),
        })
    }

    /// Get the signer's public key
    #[napi(getter)]
    pub fn pubkey(&self) -> String {
        self.inner.pubkey().to_base58()
    }

    /// Enable/disable single-order ID computation.
    #[napi(js_name = setComputeOrderId)]
    pub fn set_compute_order_id(&mut self, enabled: bool) {
        self.inner.set_order_id(enabled);
    }

    /// Enable/disable batch order ID computation for multi-order transactions.
    #[napi(js_name = setComputeBatchOrderIds)]
    pub fn set_compute_batch_order_ids(&mut self, enabled: bool) {
        self.inner.set_batch_order_ids(enabled);
    }

    /// Whether single-order ID computation is enabled.
    #[napi(js_name = computesOrderId)]
    pub fn computes_order_id(&self) -> bool {
        self.inner.computes_order_id()
    }

    /// Whether batch order ID computation is enabled.
    #[napi(js_name = computesBatchOrderIds)]
    pub fn computes_batch_order_ids(&self) -> bool {
        self.inner.computes_batch_order_ids()
    }

    /// Sign a wallet-mode preparation using this signer's key and configured network.
    #[napi]
    pub fn sign_wallet_prepared(
        &self,
        wallet: WalletPreparedMessageOutput,
    ) -> Result<SignedTransactionOutput> {
        bulk_keychain::sign_wallet_message(&self.inner, wallet.try_into()?)
            .map(Into::into)
            .map_err(|error| Error::from_reason(error.to_string()))
    }

    /// Sign raw message bytes and return a base58 Ed25519 signature.
    #[napi(js_name = "signBytes")]
    pub fn sign_bytes(&self, message: Buffer) -> String {
        self.inner.sign_bytes(&message)
    }

    /// Sign a prepared message and finalize it into a signed transaction.
    ///
    /// This supports agent-wallet flows where prepared.account is the trading
    /// account and prepared.signer is this NativeSigner's pubkey.
    #[napi(js_name = "signPrepared")]
    pub fn sign_prepared(
        &self,
        prepared: PreparedMessageOutput,
    ) -> Result<SignedTransactionOutput> {
        let signer = self.pubkey();
        if prepared.signer != signer {
            return Err(Error::from_reason(format!(
                "Prepared message signer {} does not match NativeSigner pubkey {}",
                prepared.signer, signer
            )));
        }

        if prepared.message_bytes.last().copied() != Some(self.inner.signature_domain() as u8) {
            return Err(Error::from_reason(
                "Prepared message network domain does not match signer",
            ));
        }
        let signature = self.inner.sign_bytes(&prepared.message_bytes);
        finalize_prepared_transaction(prepared, signature)
    }

    // ========================================================================
    // Simplified API
    // ========================================================================

    /// Sign a single order/cancel/cancelAll
    ///
    /// Most common use case - returns a single signed transaction.
    ///
    /// @example
    /// ```typescript
    /// const signed = signer.sign({ type: 'order', symbol: 'BTC-USD', isBuy: true, price: 100000, size: 0.1 });
    /// ```
    #[napi]
    pub fn sign(
        &mut self,
        order: OrderInput,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let order_item: OrderItem = order.try_into()?;
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign(order_item, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign multiple orders - each becomes its own transaction (parallel)
    ///
    /// each order gets independent confirmation/rejection.
    /// Automatically parallelizes when > 10 orders.
    ///
    /// @example
    /// ```typescript
    /// const orders = [order1, order2, order3];
    /// const signedTxs = signer.signAll(orders); // Returns SignedTransaction[]
    /// ```
    #[napi]
    pub fn sign_all(
        &self,
        orders: Vec<OrderInput>,
        base_nonce: Option<String>,
    ) -> Result<Vec<SignedTransactionOutput>> {
        let order_items: Result<Vec<OrderItem>> =
            orders.into_iter().map(|o| o.try_into()).collect();
        let order_items = order_items?;

        let base = parse_optional_nonce(base_nonce)?;
        let signed = self
            .inner
            .sign_all(order_items, base)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into_iter().map(Into::into).collect())
    }

    /// Sign multiple orders atomically in ONE transaction
    ///
    /// Use for bracket orders (entry + stop loss + take profit) where
    /// all orders must succeed or fail together.
    ///
    /// @example
    /// ```typescript
    /// const bracket = [entryOrder, stopLoss, takeProfit];
    /// const signed = signer.signGroup(bracket); // Returns single SignedTransaction
    /// ```
    #[napi]
    pub fn sign_group(
        &mut self,
        orders: Vec<OrderInput>,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let order_items: Result<Vec<OrderItem>> =
            orders.into_iter().map(|o| o.try_into()).collect();
        let order_items = order_items?;

        let nonce_val = parse_optional_nonce(nonce)?;
        let signed = self
            .inner
            .sign_group(order_items, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    // ========================================================================
    // Other signing methods
    // ========================================================================

    /// Sign a faucet request (testnet only)
    #[napi]
    pub fn sign_faucet(&mut self, nonce: Option<String>) -> Result<SignedTransactionOutput> {
        let nonce_val = parse_optional_nonce(nonce)?;
        let signed = self
            .inner
            .sign_faucet(nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign agent wallet creation/deletion
    #[napi]
    pub fn sign_agent_wallet(
        &mut self,
        agent_pubkey: String,
        delete: bool,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let agent =
            Pubkey::from_base58(&agent_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign_agent_wallet(agent, delete, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign builder-code recipient approval (`abc`)
    #[napi]
    pub fn sign_approve_commission_fee(
        &mut self,
        to_pubkey: String,
        fee: u32,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let to = Pubkey::from_base58(&to_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
        let signed = self
            .inner
            .sign_approve_commission_fee(to, fee as u8, parse_optional_nonce(nonce)?)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign builder-code recipient approval (`abc`)
    #[napi(js_name = "signApproveBuilderCode")]
    pub fn sign_approve_builder_code(
        &mut self,
        to_pubkey: String,
        fee: u32,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        self.sign_approve_commission_fee(to_pubkey, fee, nonce)
    }

    /// Sign builder-code recipient revocation (`rbc`)
    #[napi]
    pub fn sign_revoke_commission_fee(
        &mut self,
        to_pubkey: String,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let to = Pubkey::from_base58(&to_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
        let signed = self
            .inner
            .sign_revoke_commission_fee(to, parse_optional_nonce(nonce)?)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign builder-code recipient revocation (`rbc`)
    #[napi(js_name = "signRevokeBuilderCode")]
    pub fn sign_revoke_builder_code(
        &mut self,
        to_pubkey: String,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        self.sign_revoke_commission_fee(to_pubkey, nonce)
    }

    /// Sign user settings update
    #[napi]
    pub fn sign_user_settings(
        &mut self,
        max_leverage: Vec<LeverageSetting>,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let leverage_vec: Vec<(String, f64)> = max_leverage
            .into_iter()
            .map(|l| (l.symbol, l.leverage))
            .collect();
        let user_settings = UserSettings::new(leverage_vec);
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign_user_settings(user_settings, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign a liquidator config update (`liq`)
    #[napi]
    pub fn sign_update_liquidator_config(
        &mut self,
        config: LiquidatorConfigInput,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let signed = self
            .inner
            .sign_update_liquidator_config(config.try_into()?, parse_optional_nonce(nonce)?)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign one or more oracle price updates (`px`)
    #[napi]
    pub fn sign_oracle_prices(
        &mut self,
        oracles: Vec<OraclePriceInput>,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let oracle_prices: Vec<OraclePrice> = oracles
            .into_iter()
            .map(|o| OraclePrice {
                timestamp: o.timestamp as u64,
                asset: o.asset,
                price: o.price,
            })
            .collect();
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign_oracle_prices(oracle_prices, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign a batch Pyth oracle update (`o`)
    #[napi]
    pub fn sign_pyth_oracle(
        &mut self,
        oracles: Vec<PythOraclePriceInput>,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let pyth_oracles: Vec<PythOraclePrice> = oracles
            .into_iter()
            .map(|o| PythOraclePrice {
                timestamp: o.timestamp as u64,
                feed_index: o.feed_index as u64,
                price: o.price as u64,
                exponent: o.exponent as i16,
            })
            .collect();
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign_pyth_oracle(pyth_oracles, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign a margin transfer between accounts
    #[napi]
    pub fn sign_transfer(
        &mut self,
        from_pubkey: String,
        to_pubkey: String,
        margin_amount: f64,
        kind: Option<String>,
        nonce: Option<String>,
        symbol: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let from =
            Pubkey::from_base58(&from_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
        let to = Pubkey::from_base58(&to_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
        let kind = parse_transfer_kind(kind.as_deref())?;
        let nonce_val = parse_optional_nonce(nonce)?;

        let transfer = Transfer {
            kind,
            from,
            to,
            margin_amount,
            symbol,
        };

        let signed = self
            .inner
            .sign_transfer(transfer, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign a sub-account creation (optional initial margin transfer)
    #[napi]
    pub fn sign_create_sub_account(
        &mut self,
        name: String,
        margin_amount: Option<f64>,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let nonce_val = parse_optional_nonce(nonce)?;
        let sub_account = CreateSubAccount {
            name,
            margin_amount,
        };

        let signed = self
            .inner
            .sign_create_sub_account(sub_account, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign a sub-account removal
    #[napi]
    pub fn sign_remove_sub_account(
        &mut self,
        to_remove: String,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let target =
            Pubkey::from_base58(&to_remove).map_err(|e| Error::from_reason(e.to_string()))?;
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign_remove_sub_account(target, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign a sub-account rename
    #[napi]
    pub fn sign_rename_sub_account(
        &mut self,
        subaccount: String,
        name: String,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let account =
            Pubkey::from_base58(&subaccount).map_err(|e| Error::from_reason(e.to_string()))?;
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign_rename_sub_account(RenameSubAccount { account, name }, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    /// Sign whitelist/un-whitelist faucet access (`whitelistFaucet`)
    #[napi]
    pub fn sign_whitelist_faucet(
        &mut self,
        target_pubkey: String,
        whitelist: bool,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        let target =
            Pubkey::from_base58(&target_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
        let nonce_val = parse_optional_nonce(nonce)?;

        let signed = self
            .inner
            .sign_whitelist_faucet(target, whitelist, nonce_val)
            .map_err(|e| Error::from_reason(e.to_string()))?;

        Ok(signed.into())
    }

    // ========================================================================
    // Legacy methods (deprecated, kept for backward compatibility)
    // ========================================================================

    /// @deprecated Use sign() for single items, signAll() for batches, signGroup() for atomic
    #[napi]
    pub fn sign_order(
        &mut self,
        orders: Vec<OrderInput>,
        nonce: Option<String>,
    ) -> Result<SignedTransactionOutput> {
        // Delegates to sign_group for backward compatibility
        self.sign_group(orders, nonce)
    }

    /// @deprecated Use signAll() instead
    #[napi]
    pub fn sign_orders_batch(
        &self,
        batches: Vec<Vec<OrderInput>>,
        base_nonce: Option<String>,
    ) -> Result<Vec<SignedTransactionOutput>> {
        #[allow(deprecated)]
        {
            let order_batches: Result<Vec<Vec<OrderItem>>> = batches
                .into_iter()
                .map(|batch| batch.into_iter().map(|o| o.try_into()).collect())
                .collect();
            let order_batches = order_batches?;

            let base = parse_optional_nonce(base_nonce)?;
            let signed = self
                .inner
                .sign_orders_batch(order_batches, base)
                .map_err(|e| Error::from_reason(e.to_string()))?;

            Ok(signed.into_iter().map(Into::into).collect())
        }
    }
}

// ============================================================================
// Input/Output types for JS interop
// ============================================================================

#[napi(object)]
#[derive(Debug, Deserialize)]
pub struct OnFillInput {
    pub actions: Vec<OrderInput>,
}

#[napi(object)]
#[derive(Debug, Deserialize)]
pub struct OrderInput {
    #[napi(js_name = "type")]
    pub item_type: String,
    pub symbol: Option<String>,
    pub is_buy: Option<bool>,
    pub price: Option<f64>,
    pub size: Option<f64>,
    pub reduce_only: Option<bool>,
    pub iso: Option<bool>,
    /// Resolved isolated lane address for order ID prediction.
    #[serde(rename = "isoAccount")]
    pub iso_account: Option<String>,
    #[napi(js_name = "builderCode")]
    #[serde(rename = "builderCode")]
    pub builder_code: Option<BuilderCodeInput>,
    pub slippage: Option<f64>,
    #[napi(js_name = "slSlippage")]
    #[serde(rename = "slSlippage")]
    pub sl_slippage: Option<f64>,
    #[napi(js_name = "tpSlippage")]
    #[serde(rename = "tpSlippage")]
    pub tp_slippage: Option<f64>,
    pub order_type: Option<OrderTypeInput>,
    pub client_id: Option<String>,
    pub order_id: Option<String>,
    pub amount: Option<f64>,
    pub symbols: Option<Vec<String>>,
    pub trigger_price: Option<f64>,
    pub limit_price: Option<f64>,
    pub pmin: Option<f64>,
    pub pmax: Option<f64>,
    pub lmin: Option<f64>,
    pub lmax: Option<f64>,
    pub actions: Option<Vec<OrderInput>>,
    pub on_fill: Option<OnFillInput>,
    pub trail_bps: Option<u32>,
    pub step_bps: Option<u32>,
}

#[napi(object)]
#[derive(Debug, Deserialize)]
pub struct BuilderCodeInput {
    pub to: String,
    pub fee: u32,
}

#[napi(object)]
#[derive(Debug, Deserialize)]
pub struct OrderTypeInput {
    #[napi(js_name = "type")]
    pub type_name: String,
    pub tif: Option<String>,
    pub is_market: Option<bool>,
    pub trigger_px: Option<f64>,
}

#[napi(object)]
#[derive(Debug)]
pub struct LeverageSetting {
    pub symbol: String,
    pub leverage: f64,
}

#[napi(object)]
#[derive(Debug)]
pub struct LiquidatorInstrumentInput {
    pub symbol: String,
    #[napi(ts_type = "\"normal\" | \"paused\" | \"dump\"")]
    pub execution_mode: Option<String>,
    pub dump_retry_secs: Option<f64>,
    pub max_exposure: f64,
    pub reserve: f64,
    pub rfactor: f64,
    pub volume_percent: f64,
    pub volume_min: f64,
    pub volume_rampup: f64,
    pub max_sweep_bps: f64,
    pub max_adl_notional: f64,
    pub max_adl_percent: f64,
    pub apply_reserve: Option<bool>,
}

#[napi(object)]
#[derive(Debug)]
pub struct LiquidatorConfigInput {
    pub cross_exposure: f64,
    pub scoring_skew: f64,
    pub toxicity: f64,
    pub urgency_size_fraction: f64,
    pub sweep_sds: f64,
    pub price_to_sweep: Option<bool>,
    pub instruments: Vec<LiquidatorInstrumentInput>,
}

impl TryFrom<LiquidatorConfigInput> for LiquidatorConfig {
    type Error = Error;

    fn try_from(input: LiquidatorConfigInput) -> Result<Self> {
        Ok(Self {
            cross_exposure: input.cross_exposure,
            scoring_skew: input.scoring_skew,
            toxicity: input.toxicity,
            urgency_size_fraction: input.urgency_size_fraction,
            sweep_sds: input.sweep_sds,
            price_to_sweep: input.price_to_sweep.unwrap_or_default(),
            instruments: input
                .instruments
                .into_iter()
                .map(|i| {
                    let execution_mode = i
                        .execution_mode
                        .as_deref()
                        .map(str::parse)
                        .transpose()
                        .map_err(Error::from_reason)?
                        .unwrap_or_default();
                    let dump_retry_secs = i
                        .dump_retry_secs
                        .unwrap_or(LiquidatorInstrumentConfig::DEFAULT_DUMP_RETRY_SECS as f64);
                    if !(0.0..=9_007_199_254_740_991.0).contains(&dump_retry_secs)
                        || dump_retry_secs.fract() != 0.0
                    {
                        return Err(Error::from_reason(
                            "dumpRetrySecs must be an unsigned safe integer",
                        ));
                    }
                    Ok(LiquidatorInstrumentConfig {
                        symbol: i.symbol,
                        execution_mode,
                        dump_retry_secs: dump_retry_secs as u64,
                        max_exposure: i.max_exposure,
                        reserve: i.reserve,
                        rfactor: i.rfactor,
                        volume_percent: i.volume_percent,
                        volume_min: i.volume_min,
                        volume_rampup: if i.volume_rampup > 0.0 {
                            i.volume_rampup as u64
                        } else {
                            0
                        },
                        max_sweep_bps: i.max_sweep_bps,
                        max_adl_notional: i.max_adl_notional,
                        max_adl_percent: i.max_adl_percent,
                        apply_reserve: i.apply_reserve.unwrap_or_default(),
                    })
                })
                .collect::<Result<Vec<_>>>()?,
        })
    }
}

#[napi(object)]
#[derive(Debug)]
pub struct OraclePriceInput {
    pub timestamp: f64,
    pub asset: String,
    pub price: f64,
}

#[napi(object)]
#[derive(Debug)]
pub struct PythOraclePriceInput {
    pub timestamp: f64,
    #[napi(js_name = "feedIndex")]
    pub feed_index: f64,
    pub price: f64,
    pub exponent: i32,
}

#[napi(object)]
#[derive(Debug)]
pub struct SignedTransactionOutput {
    /// Transaction wire/signing schema.
    pub version: u32,
    /// Actions JSON as string
    pub actions: String,
    /// Nonce
    pub nonce: String,
    /// Account public key (base58)
    pub account: String,
    /// Signer public key (base58)
    pub signer: String,
    /// Signature (base58)
    pub signature: String,
    /// Pre-computed order ID for single-order transactions (base58).
    /// Computed from BULK-SDK canonical action bytes.
    pub order_id: Option<String>,
    /// Optional pre-computed order IDs for multi-order transactions.
    pub order_ids: Option<Vec<String>>,
}

impl From<bulk_keychain::SignedTransaction> for SignedTransactionOutput {
    fn from(tx: bulk_keychain::SignedTransaction) -> Self {
        Self {
            version: tx.version,
            actions: serde_json::to_string(&tx.actions).unwrap_or_default(),
            nonce: tx.nonce.to_string(),
            account: tx.account,
            signer: tx.signer,
            signature: tx.signature,
            order_id: tx.order_id,
            order_ids: tx.order_ids,
        }
    }
}

impl OrderInput {
    fn into_nested_item(self) -> Result<OrderItem> {
        if self.on_fill.is_some() {
            return Err(Error::from_reason("nested onFill is not supported"));
        }
        self.try_into()
    }
}

impl TryFrom<OrderInput> for OrderItem {
    type Error = Error;

    fn try_from(mut input: OrderInput) -> Result<Self> {
        if let Some(on_fill) = input.on_fill.take() {
            if on_fill.actions.is_empty() {
                return Err(Error::from_reason(
                    "onFill requires at least one consequent action",
                ));
            }
            let trigger = Box::new(input.try_into()?);
            let actions = on_fill
                .actions
                .into_iter()
                .map(OrderInput::into_nested_item)
                .collect::<Result<Vec<_>>>()?;
            return Ok(OrderItem::OnFill(OnFill { trigger, actions }));
        }

        match input.item_type.as_str() {
            "order" => {
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("order.symbol is required"))?;
                let is_buy = input
                    .is_buy
                    .ok_or_else(|| Error::from_reason("order.isBuy is required"))?;
                let price = input
                    .price
                    .ok_or_else(|| Error::from_reason("order.price is required"))?;
                let size = input
                    .size
                    .ok_or_else(|| Error::from_reason("order.size is required"))?;
                let reduce_only = input.reduce_only.unwrap_or(false);
                let iso = input.iso.unwrap_or(false);

                let order_type = match input.order_type {
                    Some(ot) => match ot.type_name.as_str() {
                        "limit" => {
                            let tif_str = ot.tif.as_deref().unwrap_or("GTC");
                            let tif = match tif_str.to_uppercase().as_str() {
                                "GTC" => TimeInForce::Gtc,
                                "IOC" => TimeInForce::Ioc,
                                "ALO" => TimeInForce::Alo,
                                _ => {
                                    return Err(Error::from_reason(format!(
                                        "Invalid tif: {}",
                                        tif_str
                                    )))
                                }
                            };
                            OrderType::limit(tif)
                        }
                        "trigger" | "market" => OrderType::Trigger {
                            is_market: ot.is_market.unwrap_or(true),
                            trigger_px: ot.trigger_px.unwrap_or(0.0),
                        },
                        _ => {
                            return Err(Error::from_reason(format!(
                                "Invalid orderType: {}",
                                ot.type_name
                            )))
                        }
                    },
                    None => OrderType::limit(TimeInForce::Gtc),
                };

                let client_id = input
                    .client_id
                    .map(|s| Hash::from_base58(&s))
                    .transpose()
                    .map_err(|e| Error::from_reason(format!("Invalid clientId: {}", e)))?;

                let mut order = Order {
                    symbol,
                    is_buy,
                    price,
                    size,
                    reduce_only,
                    iso,
                    iso_account: input
                        .iso_account
                        .as_deref()
                        .map(Pubkey::from_base58)
                        .transpose()
                        .map_err(|e| Error::from_reason(format!("Invalid isoAccount: {e}")))?,
                    order_type,
                    client_id: None,
                    commission: parse_builder_code(input.builder_code)?,
                    slippage: input.slippage,
                };
                if let Some(cid) = client_id {
                    order.client_id = Some(cid);
                }

                Ok(OrderItem::Order(order))
            }
            "cancel" => {
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("cancel.symbol is required"))?;
                let order_id_str = input
                    .order_id
                    .ok_or_else(|| Error::from_reason("cancel.orderId is required"))?;
                let order_id = Hash::from_base58(&order_id_str)
                    .map_err(|e| Error::from_reason(format!("Invalid orderId: {}", e)))?;

                Ok(OrderItem::Cancel(Cancel::new(symbol, order_id)))
            }
            "modify" => {
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("modify.symbol is required"))?;
                let order_id_str = input
                    .order_id
                    .ok_or_else(|| Error::from_reason("modify.orderId is required"))?;
                let amount = input
                    .amount
                    .ok_or_else(|| Error::from_reason("modify.amount is required"))?;
                let order_id = Hash::from_base58(&order_id_str)
                    .map_err(|e| Error::from_reason(format!("Invalid orderId: {}", e)))?;
                Ok(OrderItem::Modify(Modify::new(order_id, symbol, amount)))
            }
            "cancelAll" => {
                let symbols = input.symbols.unwrap_or_default();
                Ok(OrderItem::CancelAll(CancelAll::for_symbols(symbols)))
            }
            "stop" | "st" => {
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("stop.symbol is required"))?;
                let is_buy = input
                    .is_buy
                    .ok_or_else(|| Error::from_reason("stop.isBuy is required"))?;
                let size = input
                    .size
                    .ok_or_else(|| Error::from_reason("stop.size is required"))?;
                let trigger_price = input
                    .trigger_price
                    .ok_or_else(|| Error::from_reason("stop.triggerPrice is required"))?;
                let limit_price = input.limit_price.unwrap_or(f64::NAN);
                Ok(OrderItem::Stop(Stop {
                    symbol,
                    is_buy,
                    size,
                    trigger_price,
                    limit_price,
                    iso: input.iso.unwrap_or(false),
                    commission: parse_builder_code(input.builder_code)?,
                    slippage: input.slippage,
                }))
            }
            "takeProfit" | "tp" => {
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("takeProfit.symbol is required"))?;
                let is_buy = input
                    .is_buy
                    .ok_or_else(|| Error::from_reason("takeProfit.isBuy is required"))?;
                let size = input
                    .size
                    .ok_or_else(|| Error::from_reason("takeProfit.size is required"))?;
                let trigger_price = input
                    .trigger_price
                    .ok_or_else(|| Error::from_reason("takeProfit.triggerPrice is required"))?;
                let limit_price = input.limit_price.unwrap_or(f64::NAN);
                Ok(OrderItem::TakeProfit(TakeProfit {
                    symbol,
                    is_buy,
                    size,
                    trigger_price,
                    limit_price,
                    iso: input.iso.unwrap_or(false),
                    commission: parse_builder_code(input.builder_code)?,
                    slippage: input.slippage,
                }))
            }
            "range" | "rng" => {
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("range.symbol is required"))?;
                let is_buy = input
                    .is_buy
                    .ok_or_else(|| Error::from_reason("range.isBuy is required"))?;
                let size = input
                    .size
                    .ok_or_else(|| Error::from_reason("range.size is required"))?;
                let collar_min = input
                    .pmin
                    .ok_or_else(|| Error::from_reason("range.pmin is required"))?;
                let collar_max = input
                    .pmax
                    .ok_or_else(|| Error::from_reason("range.pmax is required"))?;
                let limit_min = input.lmin.unwrap_or(f64::NAN);
                let limit_max = input.lmax.unwrap_or(f64::NAN);
                Ok(OrderItem::RangeOco(RangeOco {
                    symbol,
                    is_buy,
                    size,
                    collar_min,
                    collar_max,
                    limit_min,
                    limit_max,
                    iso: input.iso.unwrap_or(false),
                    commission: parse_builder_code(input.builder_code)?,
                    sl_slippage: input.sl_slippage,
                    tp_slippage: input.tp_slippage,
                }))
            }
            "trig" => {
                if input.iso.is_some() {
                    return Err(Error::from_reason(
                        "trig.iso is not supported; remove the top-level iso field",
                    ));
                }
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("trig.symbol is required"))?;
                let is_buy = input
                    .is_buy
                    .ok_or_else(|| Error::from_reason("trig.isBuy is required"))?;
                let trigger_price = input
                    .trigger_price
                    .ok_or_else(|| Error::from_reason("trig.triggerPrice is required"))?;
                let raw_actions = input
                    .actions
                    .ok_or_else(|| Error::from_reason("trig.actions is required"))?;
                let actions: Result<Vec<OrderItem>> = raw_actions
                    .into_iter()
                    .map(OrderInput::into_nested_item)
                    .collect();
                Ok(OrderItem::TriggerBasket(TriggerBasket {
                    symbol,
                    is_buy,
                    trigger_price,
                    actions: actions?,
                }))
            }
            "onFill" | "of" => Err(Error::from_reason(
                "standalone onFill is not supported; attach onFill to its trigger order",
            )),
            "trailingStop" | "trl" => {
                let symbol = input
                    .symbol
                    .ok_or_else(|| Error::from_reason("trl.symbol is required"))?;
                let is_buy = input
                    .is_buy
                    .ok_or_else(|| Error::from_reason("trl.isBuy is required"))?;
                let size = input
                    .size
                    .ok_or_else(|| Error::from_reason("trl.size is required"))?;
                let trail_bps = input
                    .trail_bps
                    .ok_or_else(|| Error::from_reason("trl.trailBps is required"))?;
                let step_bps = input
                    .step_bps
                    .ok_or_else(|| Error::from_reason("trl.stepBps is required"))?;
                let limit_price = input.limit_price;
                Ok(OrderItem::TrailingStop(TrailingStop {
                    symbol,
                    is_buy,
                    size,
                    trail_bps,
                    step_bps,
                    limit_price,
                    iso: input.iso.unwrap_or(false),
                    commission: parse_builder_code(input.builder_code)?,
                    slippage: input.slippage,
                }))
            }
            _ => Err(Error::from_reason(format!(
                "Invalid item type: {}",
                input.item_type
            ))),
        }
    }
}

// ============================================================================
// Utility functions
// ============================================================================

/// Generate a random hash (for client order IDs)
#[napi]
pub fn random_hash() -> String {
    Hash::random().to_base58()
}

/// Get the current Unix timestamp in nanoseconds as a decimal string.
#[napi]
pub fn current_timestamp() -> String {
    bulk_keychain::nonce::current_timestamp_nanos().to_string()
}

/// Validate a base58-encoded public key
#[napi]
pub fn validate_pubkey(s: String) -> bool {
    Pubkey::from_base58(&s).is_ok()
}

/// Validate a base58-encoded hash
#[napi]
pub fn validate_hash(s: String) -> bool {
    Hash::from_base58(&s).is_ok()
}

/// Compute SHA256 hash from raw bytes.
///
/// This is a raw utility and does not apply BULK order-ID canonicalization.
#[napi]
pub fn compute_order_id(wincode_bytes: Buffer) -> String {
    Hash::from_wincode_bytes(&wincode_bytes).to_base58()
}

// ============================================================================
// External Wallet Support - Prepare/Finalize API
// ============================================================================

/// Options for preparing a message
#[napi(object)]
#[derive(Debug)]
pub struct PrepareOptions {
    /// Network signature domain: "mainnet", "testnet", or "devnet"
    pub signature_domain: String,
    /// Account public key (base58) - the trading account
    pub account: String,
    /// Signer public key (base58) - defaults to account if not provided
    pub signer: Option<String>,
    /// Decimal-string u64 nonce; defaults to Unix nanoseconds if not provided
    pub nonce: Option<String>,
}

/// Options for preparing a sub-account creation
#[napi(object)]
#[derive(Debug)]
pub struct CreateSubAccountOptions {
    /// Network signature domain: "mainnet", "testnet", or "devnet"
    pub signature_domain: String,
    /// Account public key (base58) - the master trading account
    pub account: String,
    /// Signer public key (base58) - defaults to account if not provided
    pub signer: Option<String>,
    /// Decimal-string u64 nonce; defaults to Unix nanoseconds if not provided
    pub nonce: Option<String>,
    /// Optional initial margin amount. Default 0.0
    pub margin_amount: Option<f64>,
}

/// Prepared message ready for external wallet signing
#[napi(object)]
pub struct PreparedMessageOutput {
    /// Transaction wire/signing schema.
    pub version: u32,
    /// Raw message bytes to sign (pass to wallet.signMessage())
    pub message_bytes: Buffer,
    /// Message as base58 string
    pub message_base58: String,
    /// Message as base64 string
    pub message_base64: String,
    /// Message as hex string
    pub message_hex: String,
    /// Pre-computed order ID (base58)
    pub order_id: Option<String>,
    /// Optional pre-computed order IDs for multi-order transactions.
    pub order_ids: Option<Vec<String>>,
    /// Actions JSON as string
    pub actions: String,
    /// Account public key (base58)
    pub account: String,
    /// Signer public key (base58)
    pub signer: String,
    /// Nonce used for this transaction
    pub nonce: String,
}

impl From<PreparedMessage> for PreparedMessageOutput {
    fn from(p: PreparedMessage) -> Self {
        Self {
            version: p.version,
            message_bytes: Buffer::from(p.message_bytes.clone()),
            message_base58: p.message_base58(),
            message_base64: p.message_base64(),
            message_hex: p.message_hex(),
            order_id: p.order_id,
            order_ids: p.order_ids,
            actions: serde_json::to_string(&p.actions).unwrap_or_default(),
            account: p.account,
            signer: p.signer,
            nonce: p.nonce.to_string(),
        }
    }
}

/// Prepare a single order for external wallet signing
///
/// Use this when you don't have access to the private key and need
/// to sign with an external wallet (like Phantom, Privy, etc).
///
/// @example
/// ```typescript
/// const prepared = prepareOrder(order, { account: myPubkey });
/// const signature = await wallet.signMessage(prepared.messageBytes);
/// const signed = finalizeTransaction(prepared, signature);
/// ```
#[napi]
pub fn prepare_order(order: OrderInput, options: PrepareOptions) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared = prepare_message(
        order.try_into()?,
        signature_domain,
        &account,
        signer.as_ref(),
        nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare multiple orders - each becomes its own transaction (parallel)
///
/// Each order gets independent confirmation/rejection.
///
/// @example
/// ```typescript
/// const orders = [order1, order2, order3];
/// const prepared = prepareAllOrders(orders, { account: myPubkey });
/// // Sign each with wallet, then finalize
/// ```
#[napi]
pub fn prepare_all_orders(
    orders: Vec<OrderInput>,
    options: PrepareOptions,
) -> Result<Vec<PreparedMessageOutput>> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let order_items: Result<Vec<OrderItem>> = orders.into_iter().map(|o| o.try_into()).collect();
    let order_items = order_items?;

    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let base_nonce = parse_optional_nonce(options.nonce)?;

    let prepared = prepare_all(
        order_items,
        signature_domain,
        &account,
        signer.as_ref(),
        base_nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into_iter().map(Into::into).collect())
}

/// Prepare multiple orders as ONE atomic transaction
///
/// Use for bracket orders (entry + stop loss + take profit).
///
/// @example
/// ```typescript
/// const bracket = [entryOrder, stopLoss, takeProfit];
/// const prepared = prepareOrderGroup(bracket, { account: myPubkey });
/// const signature = await wallet.signMessage(prepared.messageBytes);
/// const signed = finalizeTransaction(prepared, signature);
/// ```
#[napi]
pub fn prepare_order_group(
    orders: Vec<OrderInput>,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let order_items: Result<Vec<OrderItem>> = orders.into_iter().map(|o| o.try_into()).collect();
    let order_items = order_items?;

    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared = prepare_group(
        order_items,
        signature_domain,
        &account,
        signer.as_ref(),
        nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare agent wallet creation for external signing
///
/// @example
/// ```typescript
/// const prepared = prepareAgentWalletAuth(agentPubkey, false, { account: myPubkey });
/// const signature = await wallet.signMessage(prepared.messageBytes);
/// const signed = finalizeTransaction(prepared, signature);
/// ```
#[napi]
pub fn prepare_agent_wallet_auth(
    agent_pubkey: String,
    delete: bool,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let agent =
        Pubkey::from_base58(&agent_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared = prepare_agent_wallet(
        &agent,
        delete,
        signature_domain,
        &account,
        signer.as_ref(),
        nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare a liquidator config update for external signing
#[napi]
pub fn prepare_update_liquidator_config(
    config: LiquidatorConfigInput,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared = core_prepare_update_liquidator_config(
        config.try_into()?,
        signature_domain,
        &account,
        signer.as_ref(),
        nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare builder-code recipient approval for external signing
#[napi]
pub fn prepare_approve_commission_fee(
    to_pubkey: String,
    fee: u32,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let to = Pubkey::from_base58(&to_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared = core_prepare_approve_commission_fee(
        &to,
        fee as u8,
        signature_domain,
        &account,
        signer.as_ref(),
        nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare builder-code recipient approval for external signing
#[napi(js_name = "prepareApproveBuilderCode")]
pub fn prepare_approve_builder_code(
    to_pubkey: String,
    fee: u32,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    prepare_approve_commission_fee(to_pubkey, fee, options)
}

/// Prepare builder-code recipient revocation for external signing
#[napi]
pub fn prepare_revoke_commission_fee(
    to_pubkey: String,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let to = Pubkey::from_base58(&to_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared =
        core_prepare_revoke_commission_fee(&to, signature_domain, &account, signer.as_ref(), nonce)
            .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare builder-code recipient revocation for external signing
#[napi(js_name = "prepareRevokeBuilderCode")]
pub fn prepare_revoke_builder_code(
    to_pubkey: String,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    prepare_revoke_commission_fee(to_pubkey, options)
}

/// Prepare faucet request for external signing
#[napi]
pub fn prepare_faucet_request(options: PrepareOptions) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared = prepare_faucet(signature_domain, &account, signer.as_ref(), nonce)
        .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

fn parse_transfer_kind(kind: Option<&str>) -> Result<TransferKind> {
    match kind {
        Some("external") => Ok(TransferKind::External),
        Some("internal") | None => Ok(TransferKind::Internal),
        Some(other) => Err(Error::from_reason(format!(
            "Invalid transfer kind: {}",
            other
        ))),
    }
}

/// Options for preparing a margin transfer
#[napi(object)]
#[derive(Debug)]
pub struct TransferOptions {
    /// Network signature domain: "mainnet", "testnet", or "devnet"
    pub signature_domain: String,
    /// Account public key (base58) - the trading account
    pub account: String,
    /// Signer public key (base58) - defaults to account if not provided
    pub signer: Option<String>,
    /// Decimal-string u64 nonce; defaults to Unix nanoseconds if not provided
    pub nonce: Option<String>,
    /// "internal" (default) or "external"
    pub kind: Option<String>,
    /// Optional isolated perpetual symbol; `to` is its parent account.
    pub symbol: Option<String>,
}

/// Prepare a margin transfer for external signing
#[napi]
pub fn prepare_transfer_tx(
    from_pubkey: String,
    to_pubkey: String,
    margin_amount: f64,
    options: TransferOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let from = Pubkey::from_base58(&from_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
    let to = Pubkey::from_base58(&to_pubkey).map_err(|e| Error::from_reason(e.to_string()))?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;
    let kind = parse_transfer_kind(options.kind.as_deref())?;

    let transfer = Transfer {
        kind,
        from,
        to,
        margin_amount,
        symbol: options.symbol,
    };

    let prepared = prepare_transfer(transfer, signature_domain, &account, signer.as_ref(), nonce)
        .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare a sub-account removal for external signing
#[napi]
pub fn prepare_remove_sub_account_tx(
    to_remove: String,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let target = Pubkey::from_base58(&to_remove).map_err(|e| Error::from_reason(e.to_string()))?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared =
        prepare_remove_sub_account(target, signature_domain, &account, signer.as_ref(), nonce)
            .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare a sub-account rename for external signing
#[napi]
pub fn prepare_rename_sub_account_tx(
    subaccount: String,
    name: String,
    options: PrepareOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let subaccount =
        Pubkey::from_base58(&subaccount).map_err(|e| Error::from_reason(e.to_string()))?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let prepared = prepare_rename_sub_account(
        RenameSubAccount {
            account: subaccount,
            name,
        },
        signature_domain,
        &account,
        signer.as_ref(),
        nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Prepare a sub-account creation for external signing
#[napi]
pub fn prepare_create_sub_account_tx(
    name: String,
    options: CreateSubAccountOptions,
) -> Result<PreparedMessageOutput> {
    let signature_domain = parse_signature_domain(&options.signature_domain)?;
    let account =
        Pubkey::from_base58(&options.account).map_err(|e| Error::from_reason(e.to_string()))?;
    let signer = options
        .signer
        .map(|s| Pubkey::from_base58(&s))
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let nonce = parse_optional_nonce(options.nonce)?;

    let sub_account = CreateSubAccount {
        name,
        margin_amount: options.margin_amount,
    };

    let prepared = prepare_create_sub_account(
        sub_account,
        signature_domain,
        &account,
        signer.as_ref(),
        nonce,
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(prepared.into())
}

/// Finalize a prepared message with a signature from an external wallet
///
/// @param prepared - The prepared message from prepare* functions
/// @param signature - Base58-encoded signature from wallet.signMessage()
///
/// @example
/// ```typescript
/// const prepared = prepareOrder(order, { account: myPubkey });
/// const signature = await wallet.signMessage(prepared.messageBytes);
/// const signed = finalizeTransaction(prepared, signature);
/// // Now submit `signed` to the API
/// ```
#[napi]
pub fn finalize_prepared_transaction(
    prepared: PreparedMessageOutput,
    signature: String,
) -> Result<SignedTransactionOutput> {
    let prepared = prepared.try_into()?;
    bulk_keychain::finalize_transaction(prepared, &signature)
        .map(Into::into)
        .map_err(|error| Error::from_reason(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_basket_rejects_stale_top_level_iso() {
        let input: OrderInput = serde_json::from_value(serde_json::json!({
            "item_type": "trig",
            "symbol": "BTC-USD",
            "is_buy": true,
            "trigger_price": 100_000.0,
            "actions": [],
            "iso": true,
        }))
        .unwrap();

        let error = OrderItem::try_from(input).unwrap_err();
        assert!(error.to_string().contains("trig.iso"));
    }
}

/// Ordered Solana instruction account metadata.
#[napi(object)]
pub struct SolanaAccountMeta {
    pub pubkey: String,
    pub is_signer: bool,
    pub is_writable: bool,
}

/// Unsigned mainnet USDC instruction; submit through a Solana wallet/client.
#[napi(object)]
pub struct SolanaInstruction {
    pub program_id: String,
    pub accounts: Vec<SolanaAccountMeta>,
    pub data: Buffer,
}

impl From<bulk_keychain::solana::Instruction> for SolanaInstruction {
    fn from(instruction: bulk_keychain::solana::Instruction) -> Self {
        Self {
            program_id: instruction.program_id,
            accounts: instruction
                .accounts
                .into_iter()
                .map(|account| SolanaAccountMeta {
                    pubkey: account.pubkey,
                    is_signer: account.is_signer,
                    is_writable: account.is_writable,
                })
                .collect(),
            data: Buffer::from(instruction.data),
        }
    }
}

/// Build a mainnet USDC deposit instruction. Amount is an exact decimal u64 in base units.
#[napi]
pub fn build_deposit_instruction(owner: String, amount: String) -> Result<SolanaInstruction> {
    bulk_keychain::solana::deposit(
        &owner,
        bulk_keychain::parse_nonce_decimal(&amount)
            .map_err(|_| Error::from_reason("amount must be an unsigned 64-bit decimal string"))?,
    )
    .map(Into::into)
    .map_err(|error| Error::from_reason(error.to_string()))
}

/// Build a mainnet USDC withdrawal intent; this instruction does not transfer tokens.
#[napi]
pub fn build_withdraw_intent_instruction(
    owner: String,
    amount: String,
) -> Result<SolanaInstruction> {
    bulk_keychain::solana::request_withdraw(
        &owner,
        bulk_keychain::parse_nonce_decimal(&amount)
            .map_err(|_| Error::from_reason("amount must be an unsigned 64-bit decimal string"))?,
    )
    .map(Into::into)
    .map_err(|error| Error::from_reason(error.to_string()))
}

/// Export a base64 unsigned mainnet USDC deposit transaction for wallet signing.
#[napi]
pub fn export_deposit_transaction(
    owner: String,
    amount: String,
    recent_blockhash: String,
) -> Result<String> {
    bulk_keychain::solana::export_deposit_transaction(
        &owner,
        bulk_keychain::parse_nonce_decimal(&amount)
            .map_err(|_| Error::from_reason("amount must be an unsigned 64-bit decimal string"))?,
        &recent_blockhash,
    )
    .map_err(|error| Error::from_reason(error.to_string()))
}

/// Export a base64 unsigned mainnet USDC withdrawal-intent transaction for wallet signing.
#[napi]
pub fn export_withdraw_intent_transaction(
    owner: String,
    amount: String,
    recent_blockhash: String,
) -> Result<String> {
    bulk_keychain::solana::export_withdraw_intent_transaction(
        &owner,
        bulk_keychain::parse_nonce_decimal(&amount)
            .map_err(|_| Error::from_reason("amount must be an unsigned 64-bit decimal string"))?,
        &recent_blockhash,
    )
    .map_err(|error| Error::from_reason(error.to_string()))
}

impl TryFrom<PreparedMessageOutput> for PreparedMessage {
    type Error = Error;
    fn try_from(prepared: PreparedMessageOutput) -> Result<Self> {
        Ok(PreparedMessage {
            version: prepared.version,
            message_bytes: prepared.message_bytes.to_vec(),
            actions: serde_json::from_str(&prepared.actions)
                .map_err(|error| Error::from_reason(error.to_string()))?,
            nonce: parse_nonce(&prepared.nonce)?,
            account: prepared.account,
            signer: prepared.signer,
            order_id: prepared.order_id,
            order_ids: prepared.order_ids,
        })
    }
}

#[napi(object)]
pub struct WalletPreparedMessageOutput {
    pub prepared: PreparedMessageOutput,
    pub signature_mode: String,
    pub message_bytes: Buffer,
    pub clear_sign_message: Option<String>,
}

impl TryFrom<WalletPreparedMessageOutput> for bulk_keychain::WalletPreparedMessage {
    type Error = Error;
    fn try_from(wallet: WalletPreparedMessageOutput) -> Result<Self> {
        Ok(Self {
            prepared: wallet.prepared.try_into()?,
            signature_mode: wallet
                .signature_mode
                .parse()
                .map_err(|error: bulk_keychain::Error| Error::from_reason(error.to_string()))?,
            message_bytes: wallet.message_bytes.to_vec(),
            clear_sign_message: wallet.clear_sign_message,
        })
    }
}

/// Select explicit wallet signing bytes for an original trusted raw preparation.
#[napi]
pub fn prepare_wallet_message(
    prepared: PreparedMessageOutput,
    mode: String,
) -> Result<WalletPreparedMessageOutput> {
    let wallet = bulk_keychain::prepare_wallet_message(
        prepared.try_into()?,
        mode.parse()
            .map_err(|error: bulk_keychain::Error| Error::from_reason(error.to_string()))?,
    )
    .map_err(|error| Error::from_reason(error.to_string()))?;
    Ok(WalletPreparedMessageOutput {
        prepared: wallet.prepared.into(),
        signature_mode: mode,
        message_bytes: Buffer::from(wallet.message_bytes),
        clear_sign_message: wallet.clear_sign_message,
    })
}

/// Verify the signature over exactly the selected wallet bytes and finalize.
#[napi]
pub fn finalize_wallet_message(
    wallet: WalletPreparedMessageOutput,
    signature: String,
) -> Result<SignedTransactionOutput> {
    bulk_keychain::finalize_wallet_message(wallet.try_into()?, &signature)
        .map(Into::into)
        .map_err(|error| Error::from_reason(error.to_string()))
}
