//! Explicit wallet signature modes. Raw preparation and ordinary signing are unchanged.

use crate::prepare::{finalize_with_message, validate_prepared_message};
use crate::{Error, PreparedMessage, Pubkey, Result, SignatureDomain, SignedTransaction, Signer};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WalletSignatureMode {
    Raw,
    Base58,
    Offchain,
}

impl WalletSignatureMode {
    /// Value for the Bulk signature-mode transport hint.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Base58 => "base58",
            Self::Offchain => "offchain",
        }
    }
}

impl std::str::FromStr for WalletSignatureMode {
    type Err = Error;
    fn from_str(value: &str) -> Result<Self> {
        match value {
            "raw" => Ok(Self::Raw),
            "base58" => Ok(Self::Base58),
            "offchain" => Ok(Self::Offchain),
            _ => Err(Error::SigningFailed(
                "signature mode must be raw, base58 or offchain".into(),
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletPreparedMessage {
    /// The original raw preparation output. Order IDs are outside the signed payload.
    pub prepared: PreparedMessage,
    pub signature_mode: WalletSignatureMode,
    /// Exact bytes to sign, including the envelope for Offchain mode.
    #[serde(with = "serde_bytes")]
    pub message_bytes: Vec<u8>,
    /// Display text for Offchain mode; this alone is not the signature input.
    pub clear_sign_message: Option<String>,
}

/// Select a wallet encoding after checking the raw preparation's canonical signing bytes.
/// Offchain rejects action shapes whose canonical text has not been verified.
pub fn prepare_wallet_message(
    prepared: PreparedMessage,
    signature_mode: WalletSignatureMode,
) -> Result<WalletPreparedMessage> {
    let domain = validate_prepared_message(&prepared)?;
    encode_wallet_message(prepared, signature_mode, domain)
}

fn encode_wallet_message(
    prepared: PreparedMessage,
    signature_mode: WalletSignatureMode,
    domain: SignatureDomain,
) -> Result<WalletPreparedMessage> {
    let signer = Pubkey::from_base58(&prepared.signer)?;
    let clear_sign_message = if signature_mode == WalletSignatureMode::Offchain {
        Some(crate::clear_sign::canonical_message(&prepared)?)
    } else {
        None
    };
    let message_bytes = match signature_mode {
        WalletSignatureMode::Raw => prepared.message_bytes.clone(),
        WalletSignatureMode::Base58 => bs58::encode(&prepared.message_bytes)
            .into_string()
            .into_bytes(),
        WalletSignatureMode::Offchain => {
            let payload = clear_sign_message
                .as_ref()
                .expect("offchain text constructed above")
                .as_bytes();
            let length = u16::try_from(payload.len())
                .map_err(|_| Error::SigningFailed("offchain message exceeds 65535 bytes".into()))?;
            let mut envelope = Vec::with_capacity(85 + payload.len());
            envelope.extend_from_slice(b"\xffsolana offchain");
            envelope.push(0);
            envelope.push(domain as u8);
            envelope.extend_from_slice(&[0; 31]);
            envelope.push(if payload.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
                0
            } else {
                1
            });
            envelope.push(1);
            envelope.extend_from_slice(signer.as_bytes());
            envelope.extend_from_slice(&length.to_le_bytes());
            envelope.extend_from_slice(payload);
            envelope
        }
    };
    Ok(WalletPreparedMessage {
        prepared,
        signature_mode,
        message_bytes,
        clear_sign_message,
    })
}

/// Verify the canonical payload and selected wallet signature.
pub fn finalize_wallet_message(
    wallet: WalletPreparedMessage,
    signature: &str,
) -> Result<SignedTransaction> {
    let (wallet, _) = validate_wallet_message(wallet)?;
    finalize_with_message(wallet.prepared, signature, Some(&wallet.message_bytes))
}

/// Sign an explicit wallet mode using the configured signer and network.
pub fn sign_wallet_message(
    signer: &Signer,
    wallet: WalletPreparedMessage,
) -> Result<SignedTransaction> {
    let (wallet, domain) = validate_wallet_message(wallet)?;
    signer.check_prepared_signer(&wallet.prepared, domain)?;
    let signature = signer.sign_bytes(&wallet.message_bytes);
    finalize_with_message(wallet.prepared, &signature, Some(&wallet.message_bytes))
}

fn validate_wallet_message(
    wallet: WalletPreparedMessage,
) -> Result<(WalletPreparedMessage, SignatureDomain)> {
    let domain = validate_prepared_message(&wallet.prepared)?;
    let rebuilt = encode_wallet_message(wallet.prepared, wallet.signature_mode, domain)?;
    if rebuilt.message_bytes != wallet.message_bytes
        || rebuilt.clear_sign_message != wallet.clear_sign_message
    {
        return Err(Error::SigningFailed(
            "wallet message differs from selected encoding of the raw preparation".into(),
        ));
    }
    Ok((rebuilt, domain))
}
