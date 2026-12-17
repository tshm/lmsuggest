"""Offline only. Read authorized training events from stdin; emit no text examples."""
import hashlib
import json
import sys
import torch
from transformers import AutoModelForCausalLM, AutoTokenizer


torch.set_num_threads(1)
torch.manual_seed(0)
base = sys.argv[1]
tokenizer = AutoTokenizer.from_pretrained(base, local_files_only=True, trust_remote_code=False)
model = AutoModelForCausalLM.from_pretrained(base, local_files_only=True, trust_remote_code=False,
                                             use_safetensors=True, torch_dtype=torch.float32)
model.eval().requires_grad_(False)
head = model.get_output_embeddings()
if not isinstance(head, torch.nn.Linear):
    raise ValueError('incompatible output projection')
# Only A and B are trainable. Keep even tied input/output embeddings frozen.
a = torch.randn(2, head.in_features) / head.in_features ** .5
b = torch.zeros(head.out_features, 2)
optimizer = torch.optim.AdamW([a.requires_grad_(), b.requires_grad_()], lr=.025)


def example(prefix, suffix):
    left = tokenizer.encode(prefix, add_special_tokens=False)
    right = tokenizer.encode(suffix, add_special_tokens=False)
    if not left or not right or len(left) + len(right) > min(128, model.config.max_position_embeddings):
        return None
    ids = torch.tensor(left + right)
    # Capture actual input to the frozen LM head, including any final normalization.
    hidden = []
    handle = head.register_forward_pre_hook(lambda _module, args: hidden.append(args[0]))
    with torch.no_grad():
        logits = model(ids[:-1].unsqueeze(0), use_cache=False).logits[0, len(left)-1:]
    handle.remove()
    return hidden[0][0, len(left)-1:], logits, ids[len(left):]


rows = json.load(sys.stdin)
for _ in range(3):
    for row in rows:
        sample = example(*row)
        if sample is None:
            continue
        h, base_logits, target = sample
        loss = torch.nn.functional.cross_entropy(base_logits + (h @ a.T) @ b.T, target)
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()

# Compile the exact frozen/adapted continuation scores for known training lines.
# No held-out input crosses this boundary; unknown candidates retain fast ranking.
scores = {}
with torch.no_grad():
    for prefix, suffix in dict.fromkeys(map(tuple, rows)):
        sample = example(prefix, suffix)
        if sample is None:
            continue
        h, logits, target = sample
        key = hashlib.sha256((prefix + suffix).encode()).hexdigest()
        scores[key] = [-torch.nn.functional.cross_entropy(z, target).item()
                       for z in (logits, logits + (h @ a.T) @ b.T)]
if not scores:
    raise ValueError('no trainable continuations')
json.dump([a.tolist(), b.tolist(), scores], sys.stdout, allow_nan=False)
