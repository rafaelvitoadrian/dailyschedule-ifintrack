-- Immutable, bounded-page snapshots. Never round a fractional amount to an integer.
CREATE TABLE settlement_pairs (
    attempt text REFERENCES attempts ON DELETE CASCADE,
    transaction_id bigint,
    account_id bigint NOT NULL,
    reference text NOT NULL CHECK(length(reference)>0),
    trade_day date NOT NULL,
    settlement_day date NOT NULL,
    volume numeric NOT NULL CHECK(volume=trunc(volume) AND volume BETWEEN -9223372036854775808 AND 9223372036854775807),
    PRIMARY KEY(attempt,transaction_id)
);
