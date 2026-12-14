import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = Path("tools/scripts/gen-api-reference.py")
CONTRACTS = Path("contracts/openapi")
EXAMPLES = CONTRACTS / "request-examples.json"
PAYMENTS = CONTRACTS / "payments.v1.yaml"
OUTPUT = Path("docs/api-reference.md")


class ApiReferenceTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / SCRIPT.parent).mkdir(parents=True)
        (self.root / OUTPUT.parent).mkdir()
        shutil.copyfile(ROOT / SCRIPT, self.root / SCRIPT)
        shutil.copytree(ROOT / CONTRACTS, self.root / CONTRACTS)

    def generate(self, *args):
        return subprocess.run(
            [sys.executable, str(self.root / SCRIPT), *args],
            capture_output=True,
            text=True,
            check=False,
        )

    def edit_example(self, contract, operation, edit):
        path = self.root / EXAMPLES
        examples = json.loads(path.read_text(encoding="utf-8"))
        edit(examples[contract][operation])
        path.write_text(json.dumps(examples), encoding="utf-8")

    def test_generation_and_read_only_check(self):
        result = self.generate()
        self.assertEqual(result.returncode, 0, result.stderr)
        output = self.root / OUTPUT
        generated = output.read_text(encoding="utf-8")
        self.assertEqual((ROOT / OUTPUT).read_text(encoding="utf-8"), generated)
        self.assertIn(
            "#### `GET /v1/organizations/{organization_id}/agents/{agent_id}`",
            generated,
        )
        self.assertIn(
            "curl --request GET http://localhost:8081/v1/organizations/example-org/agents/example-agent",
            generated,
        )
        self.assertIn("X-TSIX-Signature: YOUR_BASE58_SIGNATURE", generated)
        self.assertIn(
            "curl --request POST http://localhost:8080/v1/payment_intents", generated
        )
        self.assertIn("Authorization: Bearer YOUR_MERCHANT_API_KEY", generated)
        self.assertIn("- `401` The API key is missing or invalid.", generated)
        self.assertEqual(self.generate("--check").returncode, 0)

        output.write_text("Stale reference\n", encoding="utf-8")
        result = self.generate("--check")
        self.assertEqual(result.returncode, 1)
        self.assertIn("API reference is out of date", result.stderr)
        self.assertEqual(output.read_text(encoding="utf-8"), "Stale reference\n")

    def test_contract_change_makes_reference_stale(self):
        self.assertEqual(self.generate().returncode, 0)
        path = self.root / PAYMENTS
        contract = path.read_text(encoding="utf-8")
        path.write_text(
            contract.replace("The service is up", "The process is running"),
            encoding="utf-8",
        )
        result = self.generate("--check")
        self.assertEqual(result.returncode, 1)
        self.assertIn("API reference is out of date", result.stderr)
        result = self.generate()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(
            "- `200` The process is running",
            (self.root / OUTPUT).read_text(encoding="utf-8"),
        )

    def test_new_operation_requires_example(self):
        path = self.root / PAYMENTS
        contract = path.read_text(encoding="utf-8")
        contract = contract.replace(
            "\npaths:\n",
            "\npaths:\n"
            "  /version:\n"
            "    get:\n"
            "      operationId: getVersion\n"
            "      responses:\n"
            "        '200':\n"
            "          description: The service version\n",
            1,
        )
        path.write_text(contract, encoding="utf-8")
        result = self.generate()
        self.assertEqual(result.returncode, 1)
        self.assertIn(
            "GET /version is missing a request example for getVersion", result.stderr
        )
        self.assertFalse((self.root / OUTPUT).exists())

    def test_removed_operation_leaves_a_stale_example(self):
        path = self.root / PAYMENTS
        contract = path.read_text(encoding="utf-8")
        start, end = (
            contract.index("  /readyz:"),
            contract.index("  /v1/payment_intents:"),
        )
        path.write_text(contract[:start] + contract[end:], encoding="utf-8")
        result = self.generate()
        self.assertEqual(result.returncode, 1)
        self.assertIn(
            "request examples for unknown operations ['getReadiness']", result.stderr
        )

    def test_example_drift_is_rejected(self):
        cases = [
            ("getPaymentIntent", "path", "intent_id", "Missing example path"),
            (
                "createPaymentIntent",
                "headers",
                "Idempotency-Key",
                "Missing example headers",
            ),
            (
                "createPaymentIntent",
                "json",
                "amount",
                "Missing example body properties",
            ),
        ]
        for operation, field, name, message in cases:
            with self.subTest(operation=operation, field=field):
                shutil.copyfile(ROOT / EXAMPLES, self.root / EXAMPLES)
                self.edit_example(
                    PAYMENTS.name, operation, lambda example: example[field].pop(name)
                )
                result = self.generate()
                self.assertEqual(result.returncode, 1)
                self.assertIn(message, result.stderr)

    def test_public_server_is_rejected(self):
        path = self.root / PAYMENTS
        contract = path.read_text(encoding="utf-8")
        path.write_text(
            contract.replace("http://localhost:8080", "https://example.com"),
            encoding="utf-8",
        )
        result = self.generate()
        self.assertEqual(result.returncode, 1)
        self.assertIn("No loopback HTTP server", result.stderr)
