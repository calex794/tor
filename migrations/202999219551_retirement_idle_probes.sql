-- WORKER-01. Keep the 202611168903 leaf order, predicates, advisory gate,
-- invoker privileges and work limits. Use one stable UTC cutoff per call.
CREATE OR REPLACE FUNCTION public.rec_retire_analytics_batch(p_limit integer DEFAULT 256)
RETURNS TABLE(erased_rows bigint,pending boolean)
LANGUAGE plpgsql
SET search_path=pg_catalog,public,pg_temp
SET lock_timeout='250ms'
AS $$
DECLARE item record; remaining integer:=p_limit; changed integer; has_candidate boolean;
BEGIN
    IF p_limit IS NULL OR p_limit<1 OR p_limit>1000 THEN
        RAISE EXCEPTION 'Retirement batch limit must be between 1 and 1000' USING ERRCODE='22023';
    END IF;
    erased_rows:=0;
    pending:=false;
    IF NOT pg_try_advisory_xact_lock(20261116,8903) THEN
        pending:=true;
        RETURN NEXT;
        RETURN;
    END IF;
    FOR item IN SELECT * FROM (VALUES
        ('rec_dirty_buckets','true','t.bucket_date,t.book_id','delete'),
        ('organic_discovery_dirty','true','t.bucket_date,t.book_id','delete'),
        ('rec_attribution_events','true','t.id','delete'),
        ('rec_first_conversions','true','t.subject_id,t.book_id,t.kind','delete'),
        ('organic_discovery_first_conversions','true','t.subject_id,t.book_id,t.kind','delete'),
        ('flow_book_return_anchors','true','t.subject_id,t.flow_epoch,t.book_id','delete'),
        ('event_deliveries',
            't.consumer IN (''recommendation-feedback-v1'',''flow-read-attribution-v1'')',
            't.consumer,t.event_id','delete'),
        ('rec_assignments',
            'NOT EXISTS(SELECT 1 FROM public.rec_attribution_events c WHERE c.assignment_id=t.id)
             AND NOT EXISTS(SELECT 1 FROM public.rec_first_conversions c WHERE c.assignment_id=t.id)',
            't.id','delete'),
        ('organic_discovery_touches',
            'NOT EXISTS(SELECT 1 FROM public.organic_discovery_first_conversions c WHERE c.touch_id=t.id)',
            't.id','delete'),
        ('organic_discovery_unattributed_reads','true','t.subject_id,t.book_id,t.kind','delete'),
        ('rec_reader_signals','true','t.subject_id,t.book_id','delete'),
        ('flow_book_cohorts',
            'NOT EXISTS(SELECT 1 FROM public.flow_book_return_anchors c WHERE c.cohort_id=t.id)',
            't.id','delete'),
        ('flow_visits','true','t.id','delete'),
        ('flow_visit_receipts','true','t.event_id','delete'),
        ('flow_visit_account_days','true','t.subject_id,t.flow_epoch,t.bucket_date','delete'),
        ('flow_visit_continuations','true','t.subject_id,t.flow_epoch','delete'),
        ('flow_book_action_receipts','true','t.event_id','delete'),
        ('reader_flow_book_actions','true','t.event_id','delete'),
        ('reader_flow_activity_days','true','t.subject_id,t.flow_epoch,t.book_id,t.activity_day','delete'),
        ('reader_flow_read_receipts',
            'NOT EXISTS(SELECT 1 FROM public.event_deliveries d
                WHERE d.event_id=t.event_id AND d.consumer=''flow-read-attribution-v1'')',
            't.event_id','delete'),
        ('reader_activity_days','true','t.subject_id,t.book_id,t.activity_day','delete'),
        ('reader_return_subjects','true','t.subject_id','delete'),
        ('reader_book_return_subjects','true','t.subject_id,t.book_id,t.cohort_day','delete'),
        ('ril_behavior_consents','true','t.user_id','delete'),
        ('ril_flush_transitions','true','t.batch_id,t.from_code,t.to_code,t.gap_group','delete'),
        ('ril_flush_flow','t.opted_in_html_requests>0 OR t.observed_opted_in_visit_starts>0',
            't.batch_id,t.surface_code,t.acquisition_hint','scrub'),
        ('rec_subjects',
            'NOT EXISTS(SELECT 1 FROM public.rec_feedback_state c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.rec_assignments c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.rec_first_conversions c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.rec_reader_signals c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.organic_discovery_touches c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.organic_discovery_first_conversions c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.organic_discovery_unattributed_reads c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.flow_visits c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.flow_visit_receipts c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.flow_visit_account_days c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.flow_visit_continuations c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.flow_book_cohorts c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.flow_book_action_receipts c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.reader_flow_book_actions c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.reader_flow_activity_days c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.reader_flow_read_receipts c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.reader_activity_days c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.reader_return_subjects c WHERE c.subject_id=t.subject_id)
             AND NOT EXISTS(SELECT 1 FROM public.reader_book_return_subjects c WHERE c.subject_id=t.subject_id)',
            't.subject_id','delete'),
        ('outbox_events',
            't.required_consumers && ARRAY[''recommendation-feedback-v1'',''flow-read-attribution-v1'']
             OR (cardinality(t.required_consumers)=0 AND t.delivered_at IS NULL)',
            't.id','normalize'),
        ('rec_quality_daily',
            't.bucket_date<(statement_timestamp() AT TIME ZONE ''UTC'')::date-180
             OR EXISTS(SELECT 1 FROM public.rec_analytics_invalidations i
                WHERE i.source=''recommendations'' AND i.bucket_date=t.bucket_date AND i.book_id=t.book_id)',
            't.bucket_date,t.book_id,t.surface,t.source,t.reason,t.position,t.generation,t.algorithm_version','delete'),
        ('organic_discovery_quality_daily',
            't.bucket_date<(statement_timestamp() AT TIME ZONE ''UTC'')::date-180
             OR EXISTS(SELECT 1 FROM public.rec_analytics_invalidations i
                WHERE i.source=t.source AND i.bucket_date=t.bucket_date AND i.book_id=t.book_id)',
            't.bucket_date,t.book_id,t.source','delete'),
        ('flow_visit_daily','t.cohort_day<(statement_timestamp() AT TIME ZONE ''UTC'')::date-179',
            't.cohort_day,t.acquisition_hint,t.landing_surface,t.last_surface','delete'),
        ('flow_book_daily','t.cohort_day<(statement_timestamp() AT TIME ZONE ''UTC'')::date-179',
            't.cohort_day,t.book_id,t.acquisition_hint,t.discovery_kind','delete'),
        ('reader_return_daily','t.cohort_day<(statement_timestamp() AT TIME ZONE ''UTC'')::date-180',
            't.cohort_day,t.day','delete'),
        ('reader_book_return_daily','t.cohort_day<=(statement_timestamp() AT TIME ZONE ''UTC'')::date-180',
            't.book_id,t.cohort_day,t.day','delete'),
        ('reader_return_coverage',
            't.ended_at<statement_timestamp()-interval ''180 days''
             AND t.id<>(SELECT min(id) FROM public.reader_return_coverage)
             AND NOT EXISTS(SELECT 1 FROM public.reader_return_subjects s WHERE s.coverage_epoch_id=t.id)',
            't.id','delete'),
        ('reader_book_return_coverage',
            't.ended_at<statement_timestamp()-interval ''180 days''
             AND t.id<>(SELECT min(id) FROM public.reader_book_return_coverage)',
            't.id','delete'),
        ('rec_analytics_invalidations',
            't.bucket_date<(statement_timestamp() AT TIME ZONE ''UTC'')::date-180
             AND NOT EXISTS(SELECT 1 FROM public.rec_quality_daily d
                WHERE t.source=''recommendations'' AND d.bucket_date=t.bucket_date AND d.book_id=t.book_id)
             AND NOT EXISTS(SELECT 1 FROM public.organic_discovery_quality_daily d
                WHERE d.source=t.source AND d.bucket_date=t.bucket_date AND d.book_id=t.book_id)
             AND NOT EXISTS(SELECT 1 FROM public.rec_assignments r
                WHERE t.source=''recommendations'' AND r.cohort_day=t.bucket_date AND r.book_id=t.book_id)
             AND NOT EXISTS(SELECT 1 FROM public.organic_discovery_touches r
                WHERE r.source=t.source AND r.cohort_day=t.bucket_date AND r.book_id=t.book_id)
             AND NOT EXISTS(SELECT 1 FROM public.organic_discovery_unattributed_reads r
                WHERE t.source=''unattributed'' AND r.bucket_date=t.bucket_date AND r.book_id=t.book_id)
             AND NOT EXISTS(SELECT 1 FROM public.rec_dirty_buckets q
                WHERE t.source=''recommendations'' AND q.bucket_date=t.bucket_date AND q.book_id=t.book_id)
             AND NOT EXISTS(SELECT 1 FROM public.organic_discovery_dirty q
                WHERE t.source<>''recommendations'' AND q.bucket_date=t.bucket_date AND q.book_id=t.book_id)',
            't.source,t.bucket_date,t.book_id','delete')
    ) AS work(relation_name,predicate,ordering,operation)
    LOOP
        -- Avoid planning the nineteen child checks after the subject store drains.
        IF item.relation_name='rec_subjects' AND NOT EXISTS (SELECT 1 FROM public.rec_subjects) THEN
            CONTINUE;
        END IF;
        -- A plain visibility probe sees locked candidates too. An empty table
        -- needs no write lock, modifying CTE or statement-level DELETE hooks.
        EXECUTE format('SELECT EXISTS(SELECT 1 FROM public.%I t WHERE %s)',
            item.relation_name,item.predicate) INTO has_candidate;
        CONTINUE WHEN NOT has_candidate;
        -- Only a clean pass proves idle. Includes locked rows, normalization
        -- and scrubbing, neither of which contributes to erased_rows.
        pending:=true;
        IF item.operation='delete' THEN
            EXECUTE format('WITH due AS MATERIALIZED (
                SELECT t.ctid FROM public.%I t WHERE %s ORDER BY %s
                LIMIT $1 FOR UPDATE OF t SKIP LOCKED)
                DELETE FROM public.%I t USING due WHERE t.ctid=due.ctid',
                item.relation_name,item.predicate,item.ordering,item.relation_name)
                USING remaining;
        ELSIF item.operation='scrub' THEN
            EXECUTE format('WITH due AS MATERIALIZED (
                SELECT t.ctid FROM public.%I t WHERE %s ORDER BY %s
                LIMIT $1 FOR UPDATE OF t SKIP LOCKED)
                UPDATE public.%I t SET opted_in_html_requests=0,observed_opted_in_visit_starts=0
                FROM due WHERE t.ctid=due.ctid',
                item.relation_name,item.predicate,item.ordering,item.relation_name)
                USING remaining;
        ELSE
            EXECUTE format('WITH due AS MATERIALIZED (
                SELECT t.ctid FROM public.%I t WHERE %s ORDER BY %s
                LIMIT $1 FOR UPDATE OF t SKIP LOCKED)
                UPDATE public.%I t SET required_consumers=t.required_consumers
                FROM due WHERE t.ctid=due.ctid',
                item.relation_name,item.predicate,item.ordering,item.relation_name)
                USING remaining;
        END IF;
        GET DIAGNOSTICS changed=ROW_COUNT;
        remaining:=remaining-changed;
        IF item.operation='delete' THEN erased_rows:=erased_rows+changed; END IF;
        -- Do not probe or lock later relations after exhausting the shared budget.
        EXIT WHEN remaining=0;
    END LOOP;
    RETURN NEXT;
END
$$;
COMMENT ON FUNCTION public.rec_retire_analytics_batch(integer) IS
    'Bounded legacy retirement. One shared delete/normalize/scrub budget. Only DELETE counts as erased. A busy gate or any visible candidate returns pending until a clean pass.';
