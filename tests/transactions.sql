-- Synthetic, isolated test database only. The assignments below also test exclusions.
INSERT INTO public.akunkeuangan(id) VALUES(72);
INSERT INTO public.transaksikeuangan(id,id_akuntransaksi,nominal,transaksi_date,internalreference)
SELECT i,72,9007199254740993,'2026-01-01','TEST-'||i FROM generate_series(1,103) i;
INSERT INTO public.csv_settlementinstruction_akunkeuangan(instructionreference) VALUES('TEST-2');
UPDATE public.transaksikeuangan SET archived_at=now() WHERE id=3;
