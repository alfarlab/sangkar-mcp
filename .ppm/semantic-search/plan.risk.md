# Risks and gates

## Risks

| Risiko | Respons |
|---|---|
| Trim membuang istilah Indonesia atau token kode penting. | Pisahkan korpus pemilih token dan query evaluasi. Uji istilah langka dan kueri campuran. Jika profil gagal, perbaiki korpus/kuota, bukan diam-diam gunakan all. |
| Ukuran bobot disamakan dengan RAM atau ukuran total. | Laporkan semuanya. INT8 penuh ~128 MB bobot saja, tokenizer ~18,6 MB; jangan kuantisasi F32 saat startup. |
| Cache kosong harus memverifikasi bobot dan parse tokenizer. | Ukur p95 cold CLI dari proses baru dan waktu model-open terpisah. Validasi hash tetap dijalankan; cache model hanya dalam proses. |
| Dependensi tokenizer menambah waktu build dan ukuran biner saat fitur tidak dipakai. | Gunakan fancy-regex tanpa onig/esaxx_fast/HTTP. Bandingkan clean release build dan ukuran biner dengan base commit sebelum handoff. |
| Exact scan lambat pada repo besar. | Filter sebelum hitung dan gunakan heap berbatas; ukur 10k/100k dengan dan tanpa filter. Ukur akar masalah bila gagal; ANN bukan V1. |
| FTS gagal atau kosong untuk kueri natural-language. | Escape token pada lane hybrid. Kandidat cosine tidak bergantung pada BM25. Jalur FTS lama tetap utuh. |
| Profil berubah, vektor/cursor lama ikut digunakan. | Cocokkan identitas, refresh lewat stage, tolak cursor dari ranking/generasi lain. Uji profil hilang, file terhapus, dan publish gagal. |

## Open questions

- Gate awal (usulan, belum terukur): id+en ≤80 MB total tanpa kompresi, Recall@10 turun ≤5 poin persentase dari F32 penuh, Recall@10 ≥80% untuk kueri lintas bahasa tanpa lexical hit. Ukur minimal 20 kueri per kelompok: exact, parafrasa, lintas bahasa; laporkan per kelompok. TASK-019 menyiapkan snapshot dan meminta sign-off lisensi/provenance: Tatoeba CC0 EN/ID untuk teks, ripgrep (MIT) untuk kode; TASK-003 menulis kueri asli terhadap simbol serde_json (MIT) yang tidak ikut seleksi token dan meminta persetujuan fixture sebelum scoring. Ekspor Tatoeba berganti; simpan snapshot/digest lokal. Tidak boleh lanjut bila input tidak disetujui atau gate gagal.
- Gate awal end-to-end (usulan, belum terukur): pada 100k vektor, p95 warm ≤150 ms dan tambahan peak RSS ≤200 MiB untuk id+en. Catat p95 cold end-to-end dan model-open, tanpa batas cold yang belum disepakati. Catat CPU, waktu/RSS index penuh/inkremental, waktu clean build, dan ukuran biner. Jika gagal, bawa hasil ke pengguna sebelum mengubah gate atau desain.
