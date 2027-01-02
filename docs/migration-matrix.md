# Peta migrasi

Acuan [DailySchedule Java e1f8b40](https://github.com/rafaelvitoadrian/dailyschedule/tree/e1f8b40), [GUI 117e50d](https://github.com/rafaelvitoadrian/ifintrack-web-gui/tree/117e50d), [akun Rust 9adbbd8](https://github.com/rafaelvitoadrian/akunkeuangan-service-rust/tree/9adbbd8). Status mencerminkan pengujian pada data sintetis. Belum dilakukan perbandingan output terhadap deployment Java dan data produksi.

| Modul dan sumber Java | Perilaku dan pengganti Rust | Bukti atau batas |
|---|---|---|
| common, generated, GuiScheduledEventPayload dan converter | ID, dependency, parameter, trigger dan status dalam api.rs, legacy.rs, calendar.rs | Tes konversi DTO dan detail GUI. Envelope JMS dan semua field vendor belum terverifikasi |
| gui-api, DailyScheduleController | Sembilan rute termasuk update, postpone, repeat, trigger dan force | tests/live.py dan E2E GUI |
| gui-api, DailyScheduleEventCsvController, ScheduledEventCsvController | Dua rute tabel, descriptor, tab, filter tanggal dan status | tests/live.py, filter GUI. Tidak seluruh qualifier CSV Java |
| transform, DayGenerator, FixedDayOfMonthAdjuster, DayShiftEvaluator | Frekuensi, batas hari, hari kerja, shift dan akhir bulan dalam calendar.rs | Unit test leap year dan hari libur. Aturan kalender khusus RDM perlu contoh nyata |
| transform, DailyScheduleEventsGenerator, GenerateDailyScheduleService | Instance per hari dan service, generate, regenerate, publish, delete dan operasi next | tests/live.py |
| transform, ScheduledEventUpdate, DailyScheduleService | Repeat menghasilkan ID baru, transfer, restart, tunda, ubah dependensi, force | tests/live.py mencakup repeat, tunda, force dan siklus. Transfer dan restart belum diuji terhadap Java |
| transform, DailyScheduleJob, JobScheduler, ScheduledEventTimeoutHandler | Klaim transaksional, pemulihan, audit dan penanganan hasil di worker.rs | Dua worker aktif, satu efek, timeout, penolakan hasil terlambat |
| rdm-integration, CalendarDayService, business service, operating date | Impor JSON, kalender dan izin anggota dalam PostgreSQL | Dry run, impor ulang dan pemulihan backup. Streaming perubahan RDM dan riwayat produksi perlu integrasi sumber |
| consume, produce, DailySchedulerTransformer, ScheduledEventResultListenerImpl | Outbox, API claim/result dan korelasi per attempt | Callback sintetis teruji. Integrasi wire JMS/VCIP dan aksi bisnis eksternal memerlukan konsumen |
| i18n, MessageKeys | Pesan kegagalan HTTP dan notifikasi GUI | Sebagian. Katalog pesan Java belum direplikasi seluruhnya |
| Spring, konfigurasi XML dan bootstrap | Konfigurasi environment, Docker Compose, health check, shutdown | Build multi-stage dan runtime non-root teruji |

## Daftar NamedAction

`src/trigger.rs` membuat pesan pemicu untuk 42 aksi eksternal. Tes
`tests/business.py` menggunakan penerima simulasi. Tiga aksi berikut juga
memiliki pembuat pesan bisnis Rust berdasarkan [service/eventaction pada
4acfdd5](https://github.com/rafaelvitoadrian/akunkeuangan-service-v2/tree/4acfdd55609b4a5cdad01e7a28ebcffed78a1072/src/main/java/com/vito/akunkeuangan/service/eventaction).
Untuk 39 aksi lain, source yang tersedia berakhir pada pemicu. Tidak ada
perhitungan biaya, penghapusan, penerbitan laporan, atau transaksi korporasi
otomatis dalam pengujian tersebut.


Semua nama di bawah dapat dijadikan bean pada katalog actions. Entri eksternal merepresentasikan pesan untuk pelaksana lain. Implementasi sistem settlement, corporate action, laporan, dan invoicing tidak tersedia di source scheduler. Aktifkan hanya action yang sudah memiliki konsumen tepercaya dan mapping yang diuji.

| Nama bean Java | Eksekusi |
|---|---|
| StartOfDay | Seleksi transaksi dan pembuatan pasangan SI di Rust, pengiriman via outbox |
| AddSettlementEngineRules | Outbox eksternal |
| RemoveSettlementEngineRules | Outbox eksternal |
| RunSettlementBatch | CreateBatchNotificationMsg di Rust, pengiriman via outbox |
| CancelUnmatchedSettlementInstructions | Outbox eksternal |
| DownTime | OperatingDateMsg di Rust, pengiriman via outbox |
| LogAction | Lokal |
| ErrorAction | Lokal |
| Realignment | Outbox eksternal |
| NoOp | Lokal |
| GenerateDailySchedule | Lokal |
| LateExternalReconciliation | Outbox eksternal |
| CalculateFee | Outbox eksternal |
| StartPeriodicSettlementProcessing | Outbox eksternal |
| SendSubscriptions | Outbox eksternal |
| NMHAction | Outbox eksternal |
| StartPeriodicReporting | Outbox eksternal |
| DormantAccountReports | Outbox eksternal |
| SendMonthlyInvoiceReports | Outbox eksternal |
| SendMonthlyReports | Outbox eksternal |
| SendDailyPriceReports | Outbox eksternal |
| SendDailyReports | Outbox eksternal |
| SendDailyCorporateActionReports | Outbox eksternal |
| Purge | Outbox eksternal |
| PublishDailySchedule | Lokal |
| OverduePaymentsAction | Outbox eksternal |
| CancelSubscriptionsOutSideRange | Outbox eksternal |
| InCompleteCorporateActionAction | Outbox eksternal |
| UnConfirmedCorporateActionAction | Outbox eksternal |
| CaOnEffectiveDateAction | Outbox eksternal |
| ProgressCaEventStateTransitionsAction | Outbox eksternal |
| GenerateCaEventsAction | Outbox eksternal |
| ProgressCaEventsToExecutedStateAction | Outbox eksternal |
| CalculateCaEntitlementsAndNotifyAction | Outbox eksternal |
| GenerateCaSettlementInstructionsAction | Outbox eksternal |
| CalculateCaEligibleBalancesAndNotifyIntraDayAction | Outbox eksternal |
| PreliminaryCorporateActionAction | Outbox eksternal |
| CreateExerciseCaEventAction | Outbox eksternal |
| UnprocessedCorporateAction | Outbox eksternal |
| RejectPendingElectionCancellationRequests | Outbox eksternal |
| CalculateCaEligibleBalancesAndNotifyOverdueMeetingsAction | Outbox eksternal |
| CalculateCaEntitlementsAndNotifyOverdueEventAction | Outbox eksternal |
| ProgressCaEventStateTransitionsOverdueEventAction | Outbox eksternal |
| GenerateCaPreliminaryEntitlementNotificationsOverdueEventAction | Outbox eksternal |
| GenerateCaPreliminaryEntitlementNotificationsAction | Outbox eksternal |
| CaAllExecutedAction | Outbox eksternal |
| RunCorporateActionSimulation | Outbox eksternal |
