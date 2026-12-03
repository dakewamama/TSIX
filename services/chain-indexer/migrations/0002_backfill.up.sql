CREATE TABLE chain_indexer.backfill_cursors (
    network TEXT NOT NULL,
    program TEXT NOT NULL,
    checkpoint TEXT,
    scan_head TEXT,
    scan_before TEXT,
    revision BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (network, program),
    CHECK ((scan_head IS NULL) = (scan_before IS NULL))
);
