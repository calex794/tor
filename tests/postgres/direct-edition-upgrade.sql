-- #204. Disposable PostgreSQL only. No real reader, payment, S3 or deployment.
-- Build the same immutable association used by the B/G paid delivery path.
CREATE FUNCTION pg_temp.publish_direct_fixture(ch bigint,n integer) RETURNS bigint
LANGUAGE plpgsql AS $$
DECLARE
    v bigint;
    obj uuid := gen_random_uuid();
    digest bytea := sha256(convert_to('Edition '||n,'UTF8'));
BEGIN
    INSERT INTO chapter_versions(chapter_id,version_no,body_markdown,content_sha256)
    VALUES(ch,n,NULL,digest) RETURNING id INTO v;
    INSERT INTO storage_objects(
        id,object_kind,bucket,object_key,state,size_bytes,sha256_ciphertext,
        plaintext_sha256,encrypted_dek,wrap_nonce,kek_id,object_nonce,object_aad,codec,verified_at
    ) VALUES (
        obj,'chapter','tor-upgrade-fixture','private/chapter-versions/'||obj||'.enc','ready',256,
        decode(repeat('a1',32),'hex'),digest,decode(repeat('b2',48),'hex'),
        decode(repeat('c3',12),'hex'),'content-kek-v1',decode(repeat('d4',12),'hex'),
        convert_to(concat('tor.encrypted.chapter.v1',chr(10),ch,chr(10),v,chr(10),obj,
                   chr(10),encode(digest,'hex'),chr(10)),'UTF8'),'gzip',clock_timestamp()
    );
    UPDATE storage_objects SET state='attached',attached_at=clock_timestamp() WHERE id=obj;
    UPDATE chapter_versions SET storage_object_id=obj WHERE id=v;
    INSERT INTO chapter_reader_manifests(chapter_id,version_id,storage_object_id,parser_schema,
        content_sha256,block_utf16_lengths,last_readable_block_index,last_readable_char_offset)
    VALUES(ch,v,obj,1,digest,ARRAY[9],1,9);
    INSERT INTO chapter_publications(chapter_id,version_id) VALUES(ch,v)
        ON CONFLICT(chapter_id) DO UPDATE SET version_id=EXCLUDED.version_id,published_at=now();
    INSERT INTO chapter_encrypted_release_events(chapter_id,version_id,storage_object_id)
    VALUES(ch,v,obj);
    RETURN v;
END $$;

DO $$
DECLARE
    author_id bigint;
    buyer bigint;
    second_buyer bigint;
    book bigint;
    ch bigint;
    v1 bigint;
    v2 bigint;
    v3 bigint;
    v4 bigint;
    first_id bigint;
    second_id bigint;
    first_issue timestamptz;
BEGIN
    INSERT INTO users(email_normalized,display_name,password_hash)
    VALUES ('edition-author@example.invalid','Author','$argon2id$ci-only') RETURNING id INTO author_id;
    INSERT INTO users(email_normalized,display_name,password_hash)
    VALUES ('edition-buyer@example.invalid','Reader','$argon2id$ci-only') RETURNING id INTO buyer;
    INSERT INTO users(email_normalized,display_name,password_hash)
    VALUES ('edition-second@example.invalid','Second','$argon2id$ci-only') RETURNING id INTO second_buyer;
    INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
    VALUES('direct-edition-ci','ru','Direct edition','public',author_id,'basic') RETURNING id INTO book;
    INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
    VALUES(book,1,'Paid','public','paid',175) RETURNING id INTO ch;
    v1 := pg_temp.publish_direct_fixture(ch,1);
    INSERT INTO chapter_purchase_facts(user_id,chapter_id,version_id,settlement_reference,amount_minor,currency)
    VALUES(buyer,ch,v1,'edition-original-01',175,'RUB') RETURNING id INTO first_id;
    INSERT INTO chapter_purchase_facts(user_id,chapter_id,version_id,settlement_reference,amount_minor,currency)
    VALUES(second_buyer,ch,v1,'edition-original-02',175,'RUB') RETURNING id INTO second_id;
    INSERT INTO reader_purchased_positions(user_id,purchase_id,chapter_id,version_id,block_index,char_offset)
    VALUES(buyer,first_id,ch,v1,1,7);
    INSERT INTO chapter_purchase_first_exposures(purchase_id,user_id,chapter_id,version_id,object_kind)
    VALUES(first_id,buyer,ch,v1,'chapter') RETURNING granted_at INTO first_issue;

    v2 := pg_temp.publish_direct_fixture(ch,2);
    IF NOT tor_purchase_version_readable(buyer,first_id,ch,v1)
       OR tor_purchase_version_readable(buyer,first_id,ch,v2)
       OR NOT EXISTS (SELECT 1 FROM tor_direct_edition_offers
                      WHERE purchase_id=first_id AND previous_version_id=v1 AND version_id=v2) THEN
        RAISE EXCEPTION 'publishing must offer but never replace V1';
    END IF;
    BEGIN
        INSERT INTO chapter_purchase_editions(purchase_id,user_id,chapter_id,original_version_id,version_id,previous_version_id)
        VALUES(first_id,second_buyer,ch,v1,v2,v1);
        RAISE EXCEPTION 'foreign purchase accepted';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    INSERT INTO chapter_purchase_editions(purchase_id,user_id,chapter_id,original_version_id,version_id,previous_version_id)
    VALUES(first_id,buyer,ch,v1,v2,v1);
    IF tor_purchase_version_readable(buyer,first_id,ch,v1)
       OR NOT tor_purchase_version_readable(buyer,first_id,ch,v2)
       OR EXISTS (SELECT 1 FROM tor_direct_edition_offers WHERE purchase_id=first_id)
       OR EXISTS (SELECT 1 FROM reader_purchased_positions WHERE purchase_id=first_id)
       OR NOT EXISTS (SELECT 1 FROM chapter_purchase_facts
                      WHERE id=first_id AND version_id=v1 AND amount_minor=175)
       OR (SELECT count(*) FROM chapter_purchase_facts WHERE user_id=buyer)<>1 THEN
        RAISE EXCEPTION 'expected one settlement, one V2 right and a fresh V2 cursor';
    END IF;
    INSERT INTO reader_purchased_positions(user_id,purchase_id,chapter_id,version_id,block_index,char_offset)
    VALUES(buyer,first_id,ch,v2,1,2)
    ON CONFLICT (user_id,purchase_id) DO UPDATE SET char_offset=EXCLUDED.char_offset;
    INSERT INTO chapter_purchase_first_exposures(purchase_id,user_id,chapter_id,version_id,object_kind)
    VALUES(first_id,buyer,ch,v2,'chapter') ON CONFLICT(purchase_id) DO NOTHING;
    IF NOT EXISTS (SELECT 1 FROM chapter_purchase_first_exposures
                   WHERE purchase_id=first_id AND version_id=v1 AND granted_at=first_issue)
       OR NOT EXISTS (SELECT 1 FROM reader_prior_purchased_positions
                      WHERE purchase_id=first_id AND version_id=v1 AND char_offset=7 AND revision=1)
       OR NOT EXISTS (SELECT 1 FROM reader_purchased_positions
                      WHERE purchase_id=first_id AND version_id=v2 AND char_offset=2 AND revision=1) THEN
        RAISE EXCEPTION 'V1 first issuance or progress changed';
    END IF;
    v3 := pg_temp.publish_direct_fixture(ch,3);
    BEGIN
        INSERT INTO chapter_purchase_editions(purchase_id,user_id,chapter_id,original_version_id,version_id,previous_version_id)
        VALUES(second_id,second_buyer,ch,v1,v2,v1);
        RAISE EXCEPTION 'stale V2 offer accepted after V3';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    IF NOT tor_purchase_version_readable(second_buyer,second_id,ch,v1)
       OR NOT tor_purchase_version_readable(buyer,first_id,ch,v2)
       OR NOT EXISTS (SELECT 1 FROM d001_chapter_materialization_roles
                      WHERE version_id=v2 AND is_reader_retained AND NOT is_published_head) THEN
        RAISE EXCEPTION 'publishing V3 lost the V1 or V2 pin';
    END IF;
    INSERT INTO chapter_purchase_editions(purchase_id,user_id,chapter_id,original_version_id,version_id,previous_version_id)
    VALUES(second_id,second_buyer,ch,v1,v3,v1);
    INSERT INTO chapter_purchase_first_exposures(purchase_id,user_id,chapter_id,version_id,object_kind)
    VALUES(second_id,second_buyer,ch,v3,'chapter');
    UPDATE chapters SET admin_hold=true WHERE id=ch;
    IF EXISTS (SELECT 1 FROM tor_direct_edition_offers WHERE chapter_id=ch)
       OR tor_purchase_version_readable(buyer,first_id,ch,v2) THEN
        RAISE EXCEPTION 'moderation bypass after change';
    END IF;
    UPDATE chapters SET admin_hold=false WHERE id=ch;
    INSERT INTO chapter_purchase_revocations(purchase_id,reversal_reference,reason)
    VALUES(first_id,'edition-refund-01','refund');
    IF tor_purchase_version_readable(buyer,first_id,ch,v2)
       OR EXISTS (SELECT 1 FROM tor_direct_edition_offers WHERE purchase_id=first_id) THEN
        RAISE EXCEPTION 'revocation must invalidate both the offer and the selection';
    END IF;
    BEGIN
        INSERT INTO chapter_purchase_editions(purchase_id,user_id,chapter_id,original_version_id,version_id,previous_version_id)
        VALUES(first_id,buyer,ch,v1,v3,v2);
        RAISE EXCEPTION 'revoked choice accepted';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
    VALUES(ch,4,'Unsealed') RETURNING id INTO v4;
    UPDATE chapter_publications SET version_id=v4 WHERE chapter_id=ch;
    IF EXISTS (SELECT 1 FROM tor_direct_edition_offers WHERE chapter_id=ch) THEN
        RAISE EXCEPTION 'unsealed publication offered';
    END IF;
END $$;
