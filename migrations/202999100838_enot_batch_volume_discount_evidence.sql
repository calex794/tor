-- ENOT #1467 / D-S035: optional immutable evidence for an explicitly reviewed
-- basket discount. Old command hashes, purchase facts and receipts are unchanged.
ALTER TABLE chapter_batch_commands
    ADD COLUMN volume_book_id BIGINT REFERENCES books(id) ON DELETE RESTRICT,
    ADD COLUMN volume_owner_id BIGINT REFERENCES users(id) ON DELETE RESTRICT,
    ADD COLUMN volume_book_revision BIGINT CHECK (volume_book_revision >= 0),
    ADD COLUMN volume_account_revision BIGINT CHECK (volume_account_revision >= 0),
    ADD COLUMN volume_policy_scope TEXT CHECK (volume_policy_scope IN ('account','book')),
    ADD COLUMN volume_percent SMALLINT CHECK (volume_percent BETWEEN 1 AND 99),
    ADD COLUMN volume_list_total_minor BIGINT CHECK (volume_list_total_minor > 0),
    ADD COLUMN volume_paid_total_minor BIGINT CHECK (volume_paid_total_minor > 0),
    ADD CONSTRAINT d_s035_volume_terms_complete CHECK (
        num_nonnulls(volume_book_id,volume_owner_id,volume_book_revision,
                     volume_account_revision,volume_policy_scope,volume_percent,
                     volume_list_total_minor,volume_paid_total_minor)=0
        OR (
            num_nonnulls(volume_book_id,volume_owner_id,volume_book_revision,
                         volume_account_revision,volume_policy_scope,volume_percent,
                         volume_list_total_minor,volume_paid_total_minor)=8
            AND item_count>=10 AND volume_paid_total_minor<volume_list_total_minor
            AND ((volume_policy_scope='account' AND volume_account_revision>0)
                 OR (volume_policy_scope='book' AND volume_book_revision>0))
        )
    );
ALTER TABLE chapter_batch_items
    ADD COLUMN volume_list_price_minor BIGINT CHECK (volume_list_price_minor > 0);

CREATE FUNCTION d_s035_verify_volume_evidence()
RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE line_count BIGINT;
DECLARE list_total NUMERIC;
DECLARE paid_total NUMERIC;
DECLARE correct_lines BOOLEAN;
BEGIN
    SELECT count(i.volume_list_price_minor), sum(i.volume_list_price_minor::numeric),
           sum(p.amount_minor::numeric),
           COALESCE(bool_and(i.volume_list_price_minor>=p.amount_minor
                             AND c.book_id=NEW.volume_book_id),false)
    INTO line_count,list_total,paid_total,correct_lines
    FROM chapter_batch_items i
    JOIN chapter_purchase_facts p ON p.id=i.purchase_id AND p.user_id=i.user_id
    JOIN chapters c ON c.id=p.chapter_id
    WHERE i.user_id=NEW.user_id AND i.command_key=NEW.command_key;
    IF NEW.volume_book_id IS NULL THEN
        IF line_count<>0 THEN
            RAISE EXCEPTION 'undiscounted batch contains discounted evidence' USING ERRCODE='23514';
        END IF;
    ELSIF line_count<>NEW.item_count OR list_total IS DISTINCT FROM NEW.volume_list_total_minor
          OR paid_total IS DISTINCT FROM NEW.volume_paid_total_minor OR NOT correct_lines THEN
        RAISE EXCEPTION 'incomplete or mismatched volume discount evidence' USING ERRCODE='23514';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER d_s035_volume_evidence_complete
    AFTER INSERT ON chapter_batch_commands
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION d_s035_verify_volume_evidence();
