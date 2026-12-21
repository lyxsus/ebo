"""Offline tensor runner regressions. Run as python -m conformance.check_transformers."""

import unittest
from pathlib import Path

import torch
from transformers import GPT2Config, GPT2LMHeadModel, Qwen3Config, Qwen3ForCausalLM

from tensor_run import Program

ROOT = Path(__file__).resolve().parents[1] / "examples" / "transformers"


class TensorTests(unittest.TestCase):
    def compare(self, name, model, config):
        source = (ROOT / f"{name}.ebo").read_text()
        program = Program(source)
        model.eval()
        state = {k.removeprefix("transformer."): v for k, v in model.state_dict().items()}
        ids = [2, 0, 5, 2, 9]
        with torch.inference_mode():
            ref = model(torch.tensor([ids]), use_cache=False).logits[0]
        actual = program.run(ids, state, config)
        torch.testing.assert_close(actual, ref)
        changed = program.run([*ids[:-1], 7], state, config)
        torch.testing.assert_close(actual[:-1], changed[:-1])
        self.assertFalse(torch.equal(actual[-1], changed[-1]))
        ablated = Program(source.replace("finish(x + mix(", "finish(x + 0 * mix("))
        self.assertFalse(torch.allclose(ablated.run(ids, state, config), actual))

    def test_gpt2(self):
        torch.manual_seed(17)
        cfg = GPT2Config(
            vocab_size=32,
            n_layer=2,
            bos_token_id=1,
            eos_token_id=2,
            n_head=2,
            n_embd=16,
            n_positions=32,
            attn_implementation="eager",
        )
        self.compare("gpt2", GPT2LMHeadModel(cfg), cfg.to_dict())

    def test_qwen3(self):
        torch.manual_seed(18)
        cfg = Qwen3Config(
            vocab_size=32,
            num_hidden_layers=2,
            num_attention_heads=4,
            num_key_value_heads=2,
            head_dim=8,
            hidden_size=24,
            intermediate_size=48,
            max_position_embeddings=32,
            rope_parameters={"rope_type": "default", "rope_theta": 10000.0},
            attn_implementation="eager",
        )
        self.compare("qwen3", Qwen3ForCausalLM(cfg), dict(cfg.to_dict(), rope_theta=10000.0))

    def test_fractional_head_size(self):
        with self.assertRaisesRegex(ValueError, "Nonintegral"):
            Program("logits = reshape(tokens, [3 / 2]).").run([1], {}, {})


if __name__ == "__main__":
    torch.set_num_threads(1)
    unittest.main()
