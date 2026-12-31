# Approach

## Current state

- rust/crates/sangkar-tools/src/search/handler.rs mengambil hingga 200 hit FTS5 lewat GraphReader::read_node_fts, memakai filter/deduplikasi dan cursor/budget, lalu selalu melaporkan bm25. CLI dan MCP memakai manifest tool yang sama.
- rust/crates/sangkar-store/migrations/0000_init.sql sudah punya node_vector(node_id, dim, vec) dengan cascade delete. rust/crates/sangkar-index/src/worker.rs punya jalur no-op fast index sebelum parse/bind dan publish lewat stage.
- Potion asli berisi tabel F32 500353 × 256 (~512,4 MB bobot) dan tokenizer Unigram ~18,6 MB. Profil mempertahankan tokenizer asli; satu token bisa dipakai beberapa bahasa.

## Design

- semantic_search tidak ada berarti off; {} berarti id+en; languages ["en"] memilih en, ["id"] dan ["id","en"] memilih id+en, ["all"] memilih INT8 penuh. Tolak kombinasi/label lain pada bagian ini tanpa merusak pencarian BM25. Artefak lokal per profil di <home>/models/<profile>/; tanpa download otomatis.
- Siapkan profil dari token yang dihasilkan tokenizer asli pada korpus ID/EN/kode berlisensi dengan kuota per kelompok dan himpunan token dasar. Kompakkan baris, simpan remap ID, kuantisasi simetris per baris menjadi INT8. Saat pooling, abaikan UNK/PAD dan ID yang tidak dipertahankan; jika hasil nol, lewati. Gunakan pustaka tokenizer/safetensors Rust; hindari runtime model umum. Manifest versi 1 memuat revision, profil, dimensi, preprocessing, hash file; identitas berasal dari manifest yang divalidasi.
- Embed nama simbol yang dipecah, nama qualified, signature, dan docstring yang tersedia; tanpa body. Gunakan cap input yang sama dan kontrak preprocessing yang dipin. Simpan vektor F32 LE, 256 dimensi, L2-normalized. Index baru menulis vektor di stage. Fast index saat ini bisa menulis ulang semua node. Dengan identitas sama, pakai ulang vektor lama bila QN dan input encoder tidak berubah, termasuk saat ID baris berubah. Perubahan identitas tanpa perubahan source bisa refresh vektor tanpa parse/bind. Disable/model hilang membuat query fallback; bersihkan vektor/identitas pada index berikutnya bila masih ada, bukan dari jalur read.
- mode: "hybrid" / --mode hybrid meminta natural-language search; default tetap bm25. Ambil kandidat cosine secara independen dengan exact scan streaming memakai filter path/kind dan heap top 200. Fuse lane BM25 dan cosine dengan RRF (k=60), nama exact dulu, tie-break stabil. Laporkan mode efektif; cursor terikat generasi dan ranking. Jangan mengubah sintaks atau output payload BM25 default dan jangan klaim total exact setelah candidate cap.
- Artefak hasil prep bisa dibagikan terpisah setelah lisensi, provenance, ukuran, dan kualitas lolos gate; V1 mendokumentasikan penempatan manual. Tidak ada perubahan installer atau format arsip binary.

## Phases

### phase_0: Proof of fit

Buat encoder sambil menyiapkan snapshot Potion, Tatoeba CC0 EN/ID, dan kode ripgrep yang dipin. Pisahkan simbol serde_json untuk evaluasi. Maintainer menyetujui sumber/lisensi sebelum prep dan fixture kueri sebelum scoring. Integrasi menunggu bukti kualitas dan ukuran.

### phase_1: Vector generations

Konfigurasi mesin, storage stage dan reuse di sangkar-index, lalu refresh atomik. Jalur search menunggu kontrak identitas dan lifecycle yang sudah terbukti lewat tes terfokus dan Clippy workspace.

### phase_2: Hybrid search

Baca kandidat cosine, fuse dengan BM25, lalu buka mode lewat CLI/MCP. Cocokkan panduan dengan perilaku hasil integrasi. Gate akhir mencakup definition of done repo, smoke CLI/MCP dengan profil id+en asli, benchmark, dan CI Linux/Windows pada SHA kandidat.
