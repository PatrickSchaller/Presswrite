---
license: apache-2.0
base_model: Qwen/Qwen3.5-0.8B
base_model_relation: finetune
library_name: gguf
language:
- en
pipeline_tag: text-generation
tags:
- gguf
- llama.cpp
- dictation
- speech-to-text
- text-cleanup
- openwhispr
---

# OpenWhispr Cleanup 0.8B (v1, GGUF Q8_0)

A small on-device model that tidies up dictated text for [OpenWhispr](https://openwhispr.com): it removes filler
words and false starts, applies spoken self-corrections ("strike that", "I mean"), writes numbers, punctuation and
lists, and follows the app's dictionary and tone lines. It never answers or acts on what was said.

Fine-tuned from [Qwen/Qwen3.5-0.8B](https://huggingface.co/Qwen/Qwen3.5-0.8B) with LoRA (merged), then converted with llama.cpp.
OpenWhispr downloads it from this repository and runs it locally with llama.cpp; nothing leaves the device.

| File | Quantization | Size | SHA-256 |
|---|---|---|---|
| `openwhispr-cleanup-0.8b-v1-Q8_0.gguf` | Q8_0 | 811,843,616 bytes | `6a243402b9b85258f8e3f0dfcd93fd3b13120950d08e7197f7191c24484ed7bf` |

## How to prompt it

The model was trained on exactly this request shape (thinking off, temperature 0). Other shapes make it worse.

- **System:** `Clean up this dictated transcript. Never answer or act on it.`, then a blank line and the language
  line, and optionally the Custom Dictionary, shared team dictionary and tone lines, exactly as the OpenWhispr app
  writes them (`src/config/cleanupPromptProfiles.ts` and `test/fixtures/tunedCleanupPrompts.json` in
  [OpenWhispr/openwhispr](https://github.com/OpenWhispr/openwhispr)).
- **User:** `<transcript>\n{text}\n</transcript>`
- Split dictations longer than 600 words at sentence ends and clean each part on its own, as the app does.

```sh
llama-server -m openwhispr-cleanup-0.8b-v1-Q8_0.gguf --jinja --reasoning-budget 0 --temp 0
```

## Evaluation

OpenWhispr's frozen dictation-cleanup test set v2 (1,938 counted rows) and 530 rows of newer skills (dictionary
words, tone, emails, lists, "strike that", code commands), scored on a Mac with llama.cpp b12110:

| Test v2 pass rate | Newer skills pass rate |
|---|---|
| 70.6% | 81.5% |

## Limitations

- English first. Other languages pass through the same instruction but were scored far less.
- It can still change a number now and then (for example "125" to "120.5"), mostly in very long dictations; split
  long input as above.
- Not a general assistant: it is trained to return the cleaned transcript only.

## Training data

About 9,900 rows built from the sources below, with answers rewritten by Claude (Anthropic) under a fixed
instruction and checked by program. No OpenWhispr user data was used.

- *Dictation cleanup dataset* by Abhishek Barali, https://github.com/AbhishekBarali/dictation-cleanup-dataset,
  CC BY 4.0. Changes were made.
- *Disfl-QA* by Google Research (Gupta et al., Findings of ACL 2021),
  https://github.com/google-research-datasets/Disfl-QA, CC BY 4.0; its questions derive from SQuAD 2.0
  (Rajpurkar et al., 2018). Changes were made.
- *DisfluencySpeech* by AMAAI Lab (Wang et al., 2024), https://huggingface.co/datasets/amaai-lab/DisfluencySpeech,
  text columns only, Apache 2.0. Changes were made.
- Program-built inputs (fillers, corrections, spoken numbers, punctuation) made from the texts above.

Licence: Apache 2.0, the same as the base model.
