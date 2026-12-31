# Semantic search lokal

## Objective

Temukan simbol berdasarkan makna dengan cosine similarity native Rust, termasuk query Indonesia yang mencari kode atau dokumentasi Inggris tanpa kata yang sama. Gunakan potion-multilingual-128M sebagai model dasar, dengan id+en sebagai profil default saat kemampuan ini diaktifkan.

## Scope

- Masuk: profil bahasa yang disiapkan offline, bobot INT8, vektor per simbol, kandidat cosine independen dari BM25, hybrid search CLI/MCP, dan benchmark kualitas/biaya.
- Di luar: cloud, Python/ONNX/GPU saat runtime, ANN/vector DB, tokenizer baru, pilihan bahasa bebas, fine-tuning, dan UI baru.

## Sources

- [Design](../../docs/my-product/DESIGN.md), [database](../../docs/my-product/DATABASE.md#36-optional-vectors), [search contract](../../docs/my-product/TOOLS-SPEC.md), [indexing pipeline](../../docs/my-product/INDEXING-PIPELINE.md).
- [Potion multilingual](https://huggingface.co/minishlab/potion-multilingual-128M/tree/73908c3438cf03b6a01bcb9611d62b23d0726f08), [Model2Vec Rust](https://github.com/MinishLab/model2vec-rs).

## Done when

- Setup offline dengan artefak id+en asli menemukan simbol held-out dari kueri ID yang tidak menemukannya via BM25, lewat CLI dan MCP dengan urutan yang sama. en dan all tetap pilihan. Tanpa opt-in atau model cocok, BM25 tetap bekerja.
- Benchmark mencatat Recall@10, ukuran artefak, peak RSS, waktu indexing, serta p95 cold/warm. Gate di [risiko dan gate](plan.risk.md) lolos sebelum integrasi/penyerahan terkait.
- Gate final: definition of done repo (fmt, Clippy semua target, workspace tests, goldens Linux, sh -n install.sh), tes tool dan fixture portable, replay setup offline dan benchmark. CI Linux/Windows harus hijau pada SHA kandidat yang sama. Test dan query tidak mengunduh model.
