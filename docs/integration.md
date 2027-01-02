# Kontrak, migrasi dan pengujian

## Akses

Setiap request `/dailyschedule` membawa Bearer sesi iFinTrack. Scheduler memanggil GET `/api/v1/akunkeuangan/test` di host akun tepercaya dengan redirect dinonaktifkan. API akun memvalidasi tanda tangan, expiry dan pencabutan. Scheduler mencocokkan subjek dan versi sesi dengan user aktif di database yang sama, lalu memeriksa permission profile dan role. Pengecekan service memakai ID user master pada `services.members`. Nilai null membuka layanan untuk semua pemegang hak menu, array kosong menutupnya. Batasi akses ke backend dan database. Jangan teruskan header identitas sebagai otorisasi.

| Level fungsi DailySchedule | Operasi |
|---|---|
| View, ID 2 | GET untuk layanan yang diizinkan |
| Initiate, ID 3 | Trigger, repeat, postpone |
| Approve, ID 4 | Forced run, definisi, delete, operasi admin dan rekonsiliasi |

## API

Semua rute tabel ini relatif terhadap `/dailyschedule`. Untuk mutasi gunakan JSON, ambil detail terkini sebelum perubahan. Ulangi request jaringan yang sama dengan header `Idempotency-Key` yang sama pada trigger, force, repeat, restart, transfer, postpone. Key berlaku per identitas, body dan operasi harus sama. Status 409 mengharuskan baca ulang data sebelum mengambil keputusan baru.

| Metode | Path | Masukan atau hasil |
|---|---|---|
| GET | /ping | pong |
| GET | /business-services | id, displayName, operatingDay |
| GET | /daily-schedule-event-actions | metadata action |
| GET | /event/ds | tabel definisi |
| GET | /event/scheduled | tabel jadwal, misalnya `?_batch=5&_maxItems=1000&_scheduleday=20250331&Istatus=AWAITING_TRIGGER,DONE&_business_service=91` |
| GET | /scheduledEvent/{id} | JSON detail termasuk version, parameters, dependencies dan eventAction |
| PUT | /event | Definisi dari contoh impor atau payload eventTrigger Java yang didukung |
| POST | /scheduledEvent/triggerEvent | Detail event. Backend membaca ulang status dan parameter dari PostgreSQL |
| POST | /scheduledEvent/triggerEvent/forcedRun | Detail event. Boleh melewati dependensi tertunda |
| POST | /scheduledEvent/repeat | Detail DONE atau FAILED dengan scheduledTime UTC baru. Menghasilkan ID baru |
| PUT | /scheduledEvent/postponeEvents | Array detail dengan scheduledTime masa depan. Satu transaksi |
| DELETE | /scheduledEvent/{id} | Pembatalan logis untuk event yang belum berjalan |
| DELETE | /admin/event/{id} | Menonaktifkan definisi bila graf tersisa valid |
| POST | /admin/schedule/{op} | `{"service":91,"day":"2025-03-31"}` untuk generate, regenerate, publish atau delete. Untuk next tambahkan definition |
| PUT | /admin/dependencies/{id} | `{"version":1,"dependencies":[12,13]}`. Tolak siklus dan relasi antar-service |
| POST | /admin/application | `{"service":91,"day":"2025-03-31","name":"START"}` untuk melepas event aplikasi manual |
| POST | /admin/restart | Detail event FAILED. Menjalankan ulang ID yang sama |
| POST | /admin/transfer | Seperti repeat, turut memindahkan dependensi event yang menunggu |
| POST | /admin/reconcile/{attemptId} | Lihat protokol hasil eksternal |

Kedua tabel memerlukan `_batch` dan `_maxItems` bernilai 1–10000. Kirim Accept text/plain. Baris pertama berisi descriptor, berikutnya data bertab. Kolom teks yang berisi TAB atau line break dinormalisasi menjadi spasi. Respons tabel mengikuti kebutuhan GUI. Filter generik lain milik CSV streamer Java belum dijamin.

## Format impor

Satu dokumen per business service. Gunakan [fixture](../examples/fixture.json) sebagai contoh sintetis. Ekspor ID integer yang stabil dan unik antar-service. Petakan bean lokal ke actions bawaan 1 LogAction, 2 ErrorAction, 3 NoOp, 4 GenerateDailySchedule, 5 PublishDailySchedule. Gunakan ID baru untuk action eksternal. Field opsional triggerName dan nonTransactional diteruskan ke adapter. Jangan memasukkan kredensial ke parameter event.

- `service`, `name`, opsional `members`, `operatingDay`, `autoGenerate` dan peta `calendar`. Default kalender Senin sampai Jumat, override per tanggal dengan boolean. Bila operatingDay kosong, tanggal mengikuti BUSINESS_TZ. Aktifkan autoGenerate hanya setelah definisi siap. Worker memeriksa hari aktif setiap 30 detik. Jadwal CREATED dapat langsung berjalan. PUBLISH memperbarui status instance.
- `definitions` memuat id, service, name, action, depends berupa ID definisi, parameters berupa array, dan rule. Waktu lokal berformat HH:mm:ss. Gunakan start dan optional stop inklusif, frequency ONCE, DAILY, WEEKLY, BI_WEEKLY, MONTHLY, QUARTERLY atau YEARLY. Pilihan weekday 1–7 dari Senin, business boolean, backward, previousDay, timeout detik, manual dan applicationEvent. Pada jam ganda pilih waktu pertama. Jam lokal yang tidak ada ditolak. Cek aturan dengan endpoint next sebelum cutover.
- `events` memetakan ID historis langsung. Sertakan definition, day, scheduledTime dengan offset, status, executionTime bila tersedia, dependencies berupa ID event, manual dan repeatOf sesuai kebutuhan. Susun induk lebih dulu. Rekonsiliasi IN_PROGRESS sebelum impor. Nilai nama, action dan parameter historis mengikuti definisi yang diimpor. Simpan arsip historis asli untuk audit.
- `generate` berisi tanggal yang ingin dibangkitkan sesudah impor. Pisahkan tanggal historis dari tanggal yang akan dibangkitkan. Uji konflik di salinan database. Dry run melakukan rollback transaksi. Sequence PostgreSQL dapat tetap melompati nomor. Hentikan worker selama impor. Perubahan aturan setelah impor dilakukan lewat PUT /event, lalu regenerate untuk tanggal yang belum dieksekusi.

## Protokol hasil eksternal

Provision `DISPATCH_TOKEN` acak, minimal 40 karakter, hanya di scheduler dan konsumen privat. Tanpa token, aksi eksternal gagal tertutup. Endpoint ini memakai Bearer token dispatcher, terpisah dari JWT user.

1. Konsumen memanggil POST `/internal/claim` dengan body kosong. Hasil JSON null bila kosong. Jika ada pekerjaan, simpan attemptId, id, deadline, eventAction.beanName, triggerName, parameters dan latestScheduledDay.
2. Deduplicasi **secara persisten** pada sistem tujuan berdasarkan attemptId sebelum membuat efek apa pun. Klaim yang belum selesai dapat muncul kembali setelah 60 detik dengan ID tetap. Gunakan idempotency key yang sama saat memanggil sistem keuangan. Jangan kirim ulang efek yang belum direkonsiliasi.
3. Kirim POST `/internal/result/{attemptId}` berisi `{"ok":true}` atau `{"ok":false,"reason":"rejected"}`. Respons 204 menandakan tersimpan. Hasil identik aman dikirim lagi. Hasil berbeda atau terlambat ditolak.
4. Setelah timeout, repeat dan restart diblokir. Verifikasi efek di sistem tujuan. Approver mengirim `{"applied":true,"reference":"nomor bukti"}` ke endpoint reconcile jika efek telah terjadi atau applied false jika sudah dibuktikan belum terjadi. Referensi tersimpan di audit. Rekonsiliasi tidak otomatis mengirim ulang pekerjaan.

Kontrak ini perlu adapter bila sistem tujuan hanya berbicara JMS, ObjectMessage atau VCIP. Jangan berasumsi ada jaminan exactly-once lintas sistem tanpa deduplikasi di penerima.

## Pengujian

Gunakan database lokal **sekali pakai** dengan dua layanan Rust, satu user bootstrap admin dan dua replica scheduler yang berbagi database. Set `POSTGRES_BOOTSTRAP_USER` dalam format email|password dan `DISPATCH_TOKEN` melalui lingkungan uji. Import contoh sebelum tes. Sesuaikan port lokal jika perlu.

```bash
DS_DISPOSABLE_TEST=yes DS_TEST_PORT=19092 AKUN_TEST_PORT=19091 python3 tests/live.py
```

Tes melakukan login, mengubah jadwal uji, mengeksekusi aksi, menguji timeout dan logout. Untuk mengulang dari awal gunakan database uji baru. Uji browser langsung di repo GUI tersedia dalam `scripts/test-schedule-live.cjs`.

## Pemicu dan instruksi di image mandiri 0.1.1

Field `triggerMessage` menyimpan format JSON dari `DailyScheduleJob`.
`triggerName` yang terisi memilih `ScheduledEventTriggerMsg` dengan tanggal
operasional layanan, batas waktu lokal, nama unik dan ID percobaan untuk
korelasi audit. Selain itu formatnya `EventExecutionTriggerMsg` dengan
parameter, hari sebelumnya, ID kalender lokal berupa ID layanan dan header
korelasi. Sesuaikan ID kalender lokal dengan RDM di penerima. Nilai
`actionCode` mengikuti NamedAction, atau null untuk bean khusus.

Field tambahan `command` hanya ada pada tiga pembuat pesan akun.

* `RunSettlementBatch` membentuk CreateBatchNotificationMsg dengan grup BASIC.
* `DownTime` mengisi OperatingDateMsg menggunakan tanggal lokal saat eksekusi.
* `StartOfDay` memilih transaksi aktif tanpa pasangan di tabel instruksi,
  sesuai filter layanan akun Rust. Snapshot transaksional menyimpan nominal
  bilangan bulat 64 bit tanpa pembulatan. Nilai pecahan atau di luar rentang
  menggagalkan percobaan. Jika kosong, pekerjaan selesai lokal. Jika terisi,
  ambil GET `/internal/pairs/{attemptId}` dengan Bearer dispatcher yang sama,
  lalu gunakan `?after={next}` sampai next null. Jangan konversi ID atau nominal
  ke floating point. Setiap halaman memuat maksimal 100 pasang instruksi.
  Format mengikuti SIUpdateWorker dan SettlementInstructionPairCreateConverter
  dari Java. Verifikasi pemetaan rekening penerbit 1, pihak 52, instrumen 55,
  dan jenis transaksi 4 sebelum aktivasi. Deduplicasikan setiap `messageId`
  dan periksa referensi transaksi lintas percobaan. Setelah seluruh pasangan
  terkonfirmasi, balas dengan `{"ok":true,"processed":101}` bila count 101.
  Jumlah parsial ditolak. Halaman tidak tersedia setelah penyelesaian atau
  kedaluwarsa. Terapkan kontrol akses dan retensi database untuk snapshot.

Pada instalasi mandiri dengan role runtime terbatas, hanya bila StartOfDay
benar-benar akan dihubungkan, berikan SELECT untuk kolom
`id,id_akuntransaksi,internalreference,transaksi_date,nominal,archived_at`
pada public.transaksikeuangan dan `instructionreference` pada
public.csv_settlementinstruction_akunkeuangan. Dispatcher mendapat akses
informasi keuangan lintas akun. Jangan aktifkan untuk konsumen tidak tepercaya.

Untuk tes kontrak lokal, gunakan database sekali pakai dengan migrasi kedua
layanan dan data sintetis dari `tests/transactions.sql`. Impor keluaran
`python3 tests/business.py fixture` ke CLI `dailyschedule import`. Berikan
variabel yang sama seperti pada tes live di atas dan jalankan
`python3 tests/business.py`. Tes mengirim pengakuan simulasi untuk 42 aksi.
