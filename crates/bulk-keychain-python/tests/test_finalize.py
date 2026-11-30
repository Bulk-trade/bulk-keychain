import unittest
from bulk_keychain import Keypair, Signer, prepare_order, finalize_transaction

class FinalizationTests(unittest.TestCase):
    def test_v12_version_precedes_actions_in_signed_output(self):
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
        self.assertEqual(prepared["version"], 12)

        signature = signer.sign_bytes(prepared["message_bytes"])
        prepared_without_version = prepared.copy()
        del prepared_without_version["version"]
        transactions = (
            signer.sign(order, nonce=42),
            finalize_transaction(prepared, signature),
            finalize_transaction(prepared_without_version, signature),
            signer.sign_prepared(prepared),
        )
        for transaction in transactions:
            self.assertEqual(transaction["version"], 12)
            fields = list(transaction)
            self.assertLess(fields.index("version"), fields.index("actions"))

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

if __name__ == "__main__":
    unittest.main()
