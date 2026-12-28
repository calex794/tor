-- #1467 / S030: a scheduled conversion is never transferable authority.
-- The owner update already holds the Book row. Keep B's Book -> Slot -> Cap
-- order; invalidate old grants in the same transaction, not in a worker.
CREATE FUNCTION invalidate_paid_opening_after_owner_change() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    UPDATE book_paid_free_opening_slots
    SET policy_invalidated_at = clock_timestamp()
    WHERE book_id = NEW.id
      AND closed_at IS NULL
      AND policy_invalidated_at IS NULL;

    UPDATE book_paid_opening_execution_caps
    SET enabled = false
    WHERE book_id = NEW.id
      AND enabled;

    RETURN NEW;
END;
$$;

CREATE TRIGGER book_paid_opening_fence_owner_change
AFTER UPDATE OF owner_user_id ON books
FOR EACH ROW
WHEN (OLD.owner_user_id IS DISTINCT FROM NEW.owner_user_id)
EXECUTE FUNCTION invalidate_paid_opening_after_owner_change();
