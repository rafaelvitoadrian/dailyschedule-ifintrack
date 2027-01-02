# DailySchedule untuk iFinTrack

Layanan Rust mandiri untuk menu Daily Schedule. Satu proses menjalankan API Axum, penjadwal Tokio dan worker dengan antrean PostgreSQL. Akun, sesi, izin dan database berasal dari [akunkeuangan-service-rust](https://github.com/rafaelvitoadrian/akunkeuangan-service-rust). Tabel scheduler dan riwayat SQLx berada di schema `dailyschedule`.

**Integrasi iFinTrack.** [API akun](https://github.com/rafaelvitoadrian/akunkeuangan-service-rust/commit/9adbbd8) menggunakan modul Rust dari commit `c5f5c74`. Aktifkan `DAILY_SCHEDULE_ENABLED=true` di API PostgreSQL, dengan `POSTGRES_AUTO_MIGRATE=true` pada instalasi awal. Gunakan alamat API yang sama untuk kedua host GUI dan mode `session`. Periksa `/health/dailyschedule` dan menu Daily Schedule. Pada database baru, layanan iFinTrack menyediakan dua jadwal manual untuk membuat dan memublikasikan jadwal. Tidak ada data demo atau akses dispatcher di mode ini. Jangan menjalankan worker mandiri pada schema yang juga diproses worker terintegrasi.

**Image mandiri.** Pengiriman aksi eksternal memakai HTTP dan outbox PostgreSQL. Untuk aksi seperti settlement, hubungkan konsumen yang memahami kontrak pada [panduan integrasi](docs/integration.md) dan uji rekonsiliasi terlebih dahulu. JMS/VCIP lama tidak dapat membaca format baru secara langsung. Lihat [matriks migrasi](docs/migration-matrix.md) untuk batas kompatibilitas.

## Menjalankan image

Gunakan PostgreSQL yang sudah dimigrasi layanan akun, Docker Compose v2 dan URL akun yang dapat dijangkau dari dalam kontainer. `localhost` di dalam kontainer mengacu ke kontainer itu sendiri. Pastikan koneksi database mengarah ke **nama database yang sama** dengan akun. Gunakan kredensial berbeda untuk pemilik schema dan proses scheduler.

Unduh arsip image Linux amd64 dan file SHA-256 dari [GitHub Releases](https://github.com/rafaelvitoadrian/dailyschedule-ifintrack/releases). Ekstrak source rilis atau checkout tag yang sesuai. Jalankan di root proyek dengan kedua file unduhan di direktori yang sama.

```bash
sha=$(git rev-parse HEAD)
sha256sum -c "dailyschedule-rust-$sha.sha256"
docker load -i "dailyschedule-rust-$sha.tar.gz"
export DS_IMAGE="dailyschedule-rust:$sha"
cp -n .env.example .env
```

Isi nilai nyata di `.env` dari secret manager. Simpan `DS_IMAGE` sesuai tag hasil load di konfigurasi deploy agar tetap sama saat shell berganti. Alternatif build lokal dari checkout menggunakan `docker compose build`. Gunakan jaringan privat atau HTTPS untuk API akun dan TLS terverifikasi untuk PostgreSQL. Untuk CA privat sediakan root certificate tepercaya bagi driver database.

### Migrasi satu kali

Gunakan role pemilik yang memiliki izin membuat schema. Buat role runtime terpisah tanpa hak admin melalui mekanisme pengelolaan database Anda. Contoh ini mengasumsikan role bernama `ds_runtime`. Sediakan `OWNER_URL` secara aman di shell. File grants memerlukan pemilik yang boleh memberi hak baca terbatas atas tabel akun.

```bash
: "${OWNER_URL:?Isi URL PostgreSQL pemilik schema}"
pg_dump --format=custom --file=before-schedule.dump "$OWNER_URL"
DATABASE_URL="$OWNER_URL" docker compose run --rm --no-deps scheduler migrate
psql "$OWNER_URL" -v ON_ERROR_STOP=1 -v runtime=ds_runtime -f scripts/grants.sql
```

Gunakan URL role runtime di `.env`. Bedakan host yang dapat diakses dari mesin operator dan dari jaringan Docker jika memakai nama DNS internal. Jalankan impor sebelum mengaktifkan worker.

```bash
DATABASE_URL="$OWNER_URL" docker compose run --rm -T scheduler dry-run < export.json
DATABASE_URL="$OWNER_URL" docker compose run --rm -T scheduler import < export.json
docker compose up -d --no-build scheduler
docker compose ps
curl --fail http://127.0.0.1:9092/health/ready
```

Jika belum ada data, lewati dua perintah impor. Untuk uji **khusus database sementara**, jalankan `DATABASE_URL="$OWNER_URL" docker compose run --rm scheduler demo` sebelum memulai. Perintah ini memasang 3 event manual untuk tanggal bisnis hari ini. Tidak ada seed otomatis.

## Menghubungkan GUI

Gunakan [perubahan GUI #10](https://github.com/rafaelvitoadrian/ifintrack-web-gui/pull/10) atau paket GUI dari rilis. Paket berisi hasil build Vite dan proxy Node. Dengan Node 24, jalankan dari direktori yang memuat arsip GUI.

```bash
tar -xzf ifintrack-web-gui-117e50d.tar.gz
cd ifintrack-web-gui
export AKUN_API_HOST=http://127.0.0.1:9091
export AKUN_DAILY_SCHEDULE_HOST=http://127.0.0.1:9092
export AKUN_DAILY_SCHEDULE_AUTH=session
node server/serve.cjs --port 5191
```

Buka http://127.0.0.1:5191, login dengan akun uji yang memiliki fungsi DailySchedule. Pilih Daily Schedule → iFinTrack demo → Log iFinTrack → Trigger. Periksa status DONE dan audit. Pada Cloudflare Pages gunakan kedua origin HTTPS yang dapat dijangkau Worker, set ketiga variabel di lingkungan Pages dan deploy versi GUI yang sesuai. Jangan masukkan kredensial DB, JWT signing key, atau DISPATCH_TOKEN ke GUI.

## Operasi dan pemulihan

- `PORT` mengalahkan `SERVER_PORT` dengan nilai bawaan 9092. `BUSINESS_TZ` bawaan Asia/Jakarta. `GET /health/live` memeriksa proses. `GET /health/ready` memeriksa database dan detak worker. Login dan izin diuji terpisah lewat `GET /dailyschedule/ping`.
- Saat cutover, hentikan klaim scheduler lama, tunggu hasil aktif dan rekonsiliasi efek yang belum jelas. Ekspor data, buat backup, verifikasi dry run, migrasikan data, lalu aktifkan Rust dan GUI. Hindari dua sistem berbeda memicu event yang sama.
- Untuk rollback, hentikan semua worker baru dengan `docker compose stop scheduler`. Rekonsiliasi attempts aktif dan efek eksternal. Gunakan image sebelumnya bila kompatibel dengan schema. Untuk pemulihan data, pulihkan backup ke database sementara terlebih dahulu. Validasi isi, salin hanya schema scheduler saat maintenance, lalu jalankan ulang grants. Jangan menimpa schema akun atau mengembalikan status keuangan lama. Sebelum mengaktifkan scheduler lama, pastikan tidak ada efek yang akan diputar ulang.
- Backup terjadwal, retensi audit dan pembatasan akses ke `/internal/*` perlu disediakan di infrastruktur. Jangan mengekspos antarmuka dispatcher secara publik.

## Reproduksi

`scripts/verify.sh` menjalankan fmt, Clippy, unit test, validasi Compose, build multi-stage, ekspor, checksum dan load. BuildKit mendukung `--secret id=build_ca,src=/path/to/bundle.pem` jika proxy build memerlukan CA internal. `scripts/image.sh` menggunakan Rust lokal Debian trixie untuk membangun runtime yang sama. Lihat [pengujian integrasi](docs/integration.md#pengujian) untuk syarat pengujian dengan PostgreSQL sungguhan.
