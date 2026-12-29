-- S020: directed promotional relationships, independent of REC candidate edges.
-- Keep the legacy undirected rows intact for rollback and historical review.
-- Their original source is unknown, so preserve existing display in both directions
-- as separate, independently removable edges. New application writes are directed.
CREATE TABLE book_related_directed_links (
    source_book_id bigint NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    target_book_id bigint NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (source_book_id, target_book_id),
    CHECK (source_book_id <> target_book_id)
);
CREATE INDEX book_related_directed_links_target_idx
    ON book_related_directed_links (target_book_id, source_book_id);
INSERT INTO book_related_directed_links(source_book_id, target_book_id, created_at)
SELECT smaller_book_id, larger_book_id, created_at FROM book_related_links
UNION ALL
SELECT larger_book_id, smaller_book_id, created_at FROM book_related_links;
