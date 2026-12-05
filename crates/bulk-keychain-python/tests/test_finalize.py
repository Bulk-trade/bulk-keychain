import unittest
from bulk_keychain import (
    Keypair,
    Signer,
    finalize_transaction,
    prepare_all_orders,
    prepare_order,
    prepare_order_group,
)

class FinalizationTests(unittest.TestCase):
    def test_order_fields_reject_invalid_values_before_signing(self):
        key = Keypair(bytes([1]) * 32)
        signer = Signer(key, "devnet")
        order = {
            "type": "order", "symbol": "BTC-USD", "is_buy": True,
            "price": 100.0, "size": 1.0, "reduce_only": True,
        }
        self.assertTrue(signer.sign(order, nonce=42)["actions"][0]["l"]["r"])
        for field, value in [("reduce_only", "true"), ("iso", "false")]:
            with self.subTest(field=field), self.assertRaises(TypeError):
                signer.sign({**order, field: value}, nonce=42)
        for size in (0, -1, 1e-9, float("inf")):
            with self.subTest(size=size), self.assertRaisesRegex(ValueError, "fixed-point range"):
                prepare_order({**order, "size": size}, "devnet", key.pubkey, nonce=42)

        stop = {
            "type": "stop", "symbol": "BTC-USD", "is_buy": False,
            "size": 1.0, "trigger_price": 90.0, "limit_price": None,
        }
        self.assertIsNone(signer.sign(stop, nonce=42)["actions"][0]["st"]["lim"])
        with self.assertRaisesRegex(ValueError, "limit price must be finite"):
            signer.sign({**stop, "limit_price": float("nan")}, nonce=42)
        with self.assertRaises(TypeError):
            signer.sign({"type": "cancel_all", "symbols": 1}, nonce=42)

    def test_exchange_outputs_omit_explicit_version(self):
        key = Keypair(bytes([1]) * 32)
        signer = Signer(key, "devnet")
        order = {
            "type": "order",
            "symbol": "BTC-USD",
            "is_buy": True,
            "price": 100.0,
            "size": 1.0,
        }
        prepared = prepare_order(order, "devnet", key.pubkey, nonce=42)
        self.assertNotIn("version", prepared)

        signature = signer.sign_bytes(prepared["message_bytes"])
        transactions = (
            signer.sign(order, nonce=42),
            finalize_transaction(prepared, signature),
            signer.sign_prepared(prepared),
        )
        for transaction in transactions:
            self.assertNotIn("version", transaction)
            self.assertEqual(transaction["signature"], signature)

    def test_oracle_volume_is_optional_and_signed(self):
        signer = Signer(Keypair(bytes([1]) * 32), "devnet")
        legacy = signer.sign_oracle_prices([(3, "BTC-USD", 100.0)], nonce=42)
        framed = signer.sign_oracle_prices([(3, "BTC-USD", 100.0, 1.25, 2.5)], nonce=42)
        self.assertNotIn("bv", legacy["actions"][0]["px"])
        self.assertEqual(framed["actions"][0]["px"]["bv"], 1.25)
        self.assertEqual(framed["actions"][0]["px"]["sv"], 2.5)
        self.assertNotEqual(legacy["signature"], framed["signature"])

    def test_signature_and_metadata(self):
        key = Keypair(bytes([1]) * 32)
        signer = Signer(key, "devnet")
        prepared = prepare_order({"type":"order", "symbol":"BTC-USD", "is_buy":True,
                                  "price":100.0, "size":1.0}, "devnet", key.pubkey, nonce=42)
        signature = signer.sign_bytes(prepared["message_bytes"])
        self.assertEqual(finalize_transaction(prepared, signature)["signature"], signature)
        self.assertEqual(signer.sign_prepared(prepared)["signature"], signature)
        for invalid in ("bad", "1" * 64):
            with self.assertRaises(ValueError):
                finalize_transaction(prepared, invalid)
        other = Keypair(bytes([2]) * 32).pubkey
        for changes in ({"account":other}, {"signer":other}, {"nonce":43}, {"actions":"bad"}, {"message_bytes":bytes()}):
            with self.assertRaises(ValueError):
                finalize_transaction({**prepared, **changes}, signature)

    def test_sign_prepared_enforces_network(self):
        key = Keypair(bytes([1]) * 32)
        signer = Signer(key, "devnet")
        prepared = prepare_order({"type":"order", "symbol":"BTC-USD", "is_buy":True,
                                  "price":100.0, "size":1.0}, "mainnet", key.pubkey, nonce=42)
        with self.assertRaisesRegex(ValueError, "network domain"):
            signer.sign_prepared(prepared)
        self.assertEqual(Signer(key, "mainnet").sign_prepared(prepared)["nonce"], 42)
        self.assertEqual(finalize_transaction(prepared, signer.sign_bytes(prepared["message_bytes"]))["nonce"], 42)

    def test_sign_prepared_rejects_changed_actions(self):
        key = Keypair(bytes([1]) * 32)
        account = Keypair(bytes([2]) * 32).pubkey
        signer = Signer(key, "devnet")
        prepared = prepare_order(
            {"type": "order", "symbol": "BTC-USD", "is_buy": True, "price": 100.0, "size": 1.0},
            "devnet", account, signer=key.pubkey, nonce=42,
        )
        self.assertEqual(signer.sign_prepared(prepared)["account"], account)
        changed = {**prepared, "actions": [{"l": {**prepared["actions"][0]["l"], "px": 101.0}}]}
        with self.assertRaisesRegex(ValueError, "prepared actions do not match"):
            signer.sign_prepared(changed)

    def test_inline_on_fill_survives_direct_signing_and_batch_preparation(self):
        key = Keypair(bytes([1]) * 32)
        signer = Signer(key, "devnet")
        nonce = 9_007_199_254_740_993
        order = {
            "type": "order", "symbol": "BTC-USD", "is_buy": True,
            "price": 100.0, "size": 1.0,
        }
        stop = {
            "type": "stop", "symbol": "BTC-USD", "is_buy": False,
            "size": 1.0, "trigger_price": 90.0, "slippage": 25,
        }
        on_fill = {**order, "on_fill": {"actions": [stop]}}
        prepared = prepare_order(on_fill, "devnet", key.pubkey, nonce=nonce)
        expected = signer.sign_prepared(prepared)
        callback = expected["actions"][0]["of"]
        self.assertEqual(callback["trigger"]["l"]["px"], 100.0)
        self.assertEqual(callback["actions"][0]["st"]["slippage"], 25)

        self.assertEqual(signer.sign(on_fill, nonce=nonce), expected)
        self.assertEqual(signer.sign_all([on_fill], base_nonce=nonce), [expected])
        self.assertEqual(signer.sign_group([on_fill], nonce=nonce), expected)
        prepared_all = prepare_all_orders([on_fill], "devnet", key.pubkey, base_nonce=nonce)
        self.assertEqual(signer.sign_prepared(prepared_all[0]), expected)
        prepared_group = prepare_order_group([on_fill], "devnet", key.pubkey, nonce=nonce)
        self.assertEqual(signer.sign_prepared(prepared_group), expected)

        with self.assertRaisesRegex(ValueError, "at least one"):
            signer.sign({**order, "on_fill": {"actions": []}}, nonce=nonce)
        with self.assertRaisesRegex(ValueError, "nested on_fill"):
            signer.sign({**order, "on_fill": {"actions": [on_fill]}}, nonce=nonce)
        with self.assertRaisesRegex(ValueError, "market or limit"):
            signer.sign({**stop, "on_fill": on_fill["on_fill"]}, nonce=nonce)

if __name__ == "__main__":
    unittest.main()
