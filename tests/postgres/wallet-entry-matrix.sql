-- #378 / #850. Run only after migrations-smoke.sql, in the two disposable
-- PG18 databases. Exercise immediate journal constraints, then roll back.
-- Deferred posting and settlement evidence belongs to the commerce tests.
BEGIN;
DO $wallet_matrix$
DECLARE
    buyer bigint;
    other_user bigint;
    book bigint;
    chapter bigint;
    edition bigint;
    purchase bigint;
    layer bigint;
    revision bigint;
    offer bigint;
    term bigint;
    probe record;
    guard text;
    expected_balance bigint := 1000;
    accepted integer := 0;
    rejected integer := 0;
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade') THEN
        RAISE EXCEPTION 'wallet matrix requires a disposable migration database';
    END IF;
    SELECT id, owner_user_id INTO STRICT book, other_user
      FROM books WHERE source_identity='ci-public-book';
    INSERT INTO users(email_normalized,display_name,password_hash)
      VALUES('wallet-matrix@example.invalid','Wallet fixture','$argon2id$ci-placeholder')
      RETURNING id INTO buyer;
    INSERT INTO reader_wallet_accounts(user_id,balance_minor)
      VALUES(buyer,1000),(other_user,1000);
    INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
      VALUES(book,99,'Wallet fixture','public','paid',100) RETURNING id INTO chapter;
    INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
      VALUES(chapter,1,'Wallet fixture') RETURNING id INTO edition;
    INSERT INTO chapter_purchase_facts
      (user_id,chapter_id,version_id,amount_minor,currency,settlement_reference)
      VALUES(buyer,chapter,edition,100,'RUB','matrix-direct-01') RETURNING id INTO purchase;
    INSERT INTO commerce_layers(owner_user_id,title)
      VALUES(other_user,'Wallet fixture') RETURNING id INTO layer;
    INSERT INTO commerce_layer_versions(layer_id,version_no)
      VALUES(layer,1) RETURNING id INTO revision;
    INSERT INTO commerce_layer_offers(layer_id,revision,term_kind,price_minor)
      VALUES(layer,1,'prepaid_30d',100) RETURNING id INTO offer;
    INSERT INTO commerce_layer_terms
      (user_id,layer_id,offer_id,base_version_id,access_origin_version_id,
       term_kind,amount_minor,started_at,expires_at)
      VALUES(buyer,layer,offer,revision,revision,'prepaid_30d',100,now(),now()+interval '30 days')
      RETURNING id INTO term;

    -- Try the wrong owner before any valid insert can mask the FK with a unique error.
    FOR probe IN SELECT * FROM (VALUES
        ('chapter_purchase',purchase,NULL::bigint,'reader_wallet_entries_purchase_id_user_id_fkey'),
        ('layer_purchase',NULL::bigint,term,'wallet_layer_term_owner')
    ) AS cases(label,direct_id,term_id,expected)
    LOOP
        BEGIN
            INSERT INTO reader_wallet_entries
              (user_id,kind,delta_minor,balance_after_minor,reference,purchase_id,layer_term_id)
              VALUES(other_user,probe.label,-100,900,'matrix-other',probe.direct_id,probe.term_id);
            RAISE EXCEPTION 'accepted foreign owner for %', probe.label;
        EXCEPTION WHEN foreign_key_violation THEN
            GET STACKED DIAGNOSTICS guard = CONSTRAINT_NAME;
            IF guard IS DISTINCT FROM probe.expected THEN RAISE; END IF;
        END;
    END LOOP;

    BEGIN
        INSERT INTO reader_wallet_entries
          (user_id,kind,delta_minor,balance_after_minor,reference)
          VALUES(buyer,'unknown_wallet_kind',100,1100,'matrix-unknown');
        RAISE EXCEPTION 'accepted unknown wallet kind';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS guard = CONSTRAINT_NAME;
        IF guard <> 'reader_wallet_entries_kind_check' THEN RAISE; END IF;
    END;

    -- Seven legal shapes out of 7 kinds x 2 signs x 4 combinations of references.
    FOR probe IN
        SELECT labels.*, amount, direct_id, term_id,
               (amount=expected_amount AND (direct_id IS NOT NULL)=needs_direct
                AND (term_id IS NOT NULL)=needs_term) AS valid
        FROM (VALUES
            ('verified_funding',100,false,false),
            ('chapter_purchase',-100,true,false),
            ('chapter_refund',100,true,false),
            ('chapter_swap_credit',100,true,false),
            ('layer_purchase',-100,false,true),
            ('creator_earning_credit',100,false,false),
            ('creator_payout_debit',-100,false,false)
        ) AS labels(label,expected_amount,needs_direct,needs_term)
        CROSS JOIN (VALUES (-100),(100)) AS direction(amount)
        CROSS JOIN (VALUES (NULL::bigint),(purchase)) AS direct_ref(direct_id)
        CROSS JOIN (VALUES (NULL::bigint),(term)) AS layer_ref(term_id)
    LOOP
        BEGIN
            UPDATE reader_wallet_accounts SET balance_minor=balance_minor+probe.amount
              WHERE user_id=buyer;
            INSERT INTO reader_wallet_entries
              (user_id,kind,delta_minor,balance_after_minor,reference,purchase_id,layer_term_id)
              SELECT buyer,probe.label,probe.amount,balance_minor,'matrix-'||probe.label,
                     probe.direct_id,probe.term_id FROM reader_wallet_accounts WHERE user_id=buyer;
            IF NOT probe.valid THEN RAISE EXCEPTION 'accepted invalid %', probe.label; END IF;
            accepted := accepted + 1;
            expected_balance := expected_balance + probe.amount;
        EXCEPTION WHEN check_violation THEN
            GET STACKED DIAGNOSTICS guard = CONSTRAINT_NAME;
            IF probe.valid OR guard <> 'wallet_entry_direction' THEN RAISE; END IF;
            rejected := rejected + 1;
        END;
        IF (SELECT balance_minor FROM reader_wallet_accounts WHERE user_id=buyer)
               IS DISTINCT FROM expected_balance
           OR (SELECT count(*) FROM reader_wallet_entries WHERE user_id=buyer) <> accepted THEN
            RAISE EXCEPTION 'journal or balance changed unexpectedly for %', probe.label;
        END IF;
    END LOOP;
    IF (accepted,rejected) <> (7,49) THEN RAISE EXCEPTION 'incomplete wallet matrix'; END IF;

    FOR probe IN SELECT * FROM (VALUES
        ('layer_purchase','wallet_layer_term_once'),
        ('chapter_refund','d06_unique_buyer_wallet_refund_per_purchase'),
        ('chapter_swap_credit','d06_one_swap_wallet_credit')
    ) AS cases(label,expected)
    LOOP
        BEGIN
            INSERT INTO reader_wallet_entries
              (user_id,kind,delta_minor,balance_after_minor,reference,purchase_id,layer_term_id)
              SELECT user_id,kind,delta_minor,balance_after_minor,'duplicate-'||kind,purchase_id,layer_term_id
                FROM reader_wallet_entries WHERE user_id=buyer AND kind=probe.label;
            RAISE EXCEPTION 'missing unique guard for %', probe.label;
        EXCEPTION WHEN unique_violation THEN
            GET STACKED DIAGNOSTICS guard = CONSTRAINT_NAME;
            IF guard IS DISTINCT FROM probe.expected THEN RAISE; END IF;
        END;
    END LOOP;

    IF (SELECT count(*) FROM reader_wallet_entries WHERE user_id=buyer) <> 7
       OR (SELECT balance_minor FROM reader_wallet_accounts WHERE user_id=buyer) <> 1100
       OR EXISTS (SELECT 1 FROM reader_wallet_entries WHERE user_id=other_user) THEN
        RAISE EXCEPTION 'unexpected journal or balance after rejected entries';
    END IF;
END
$wallet_matrix$;
ROLLBACK;

DO $wallet_rollback$
BEGIN
    IF EXISTS (SELECT 1 FROM users WHERE email_normalized='wallet-matrix@example.invalid')
       OR EXISTS (SELECT 1 FROM reader_wallet_entries WHERE reference LIKE 'matrix-%')
       OR EXISTS (SELECT 1 FROM reader_wallet_accounts a JOIN books b ON b.owner_user_id=a.user_id
                   WHERE b.source_identity='ci-public-book') THEN
        RAISE EXCEPTION 'wallet fixture survived rollback';
    END IF;
END
$wallet_rollback$;
