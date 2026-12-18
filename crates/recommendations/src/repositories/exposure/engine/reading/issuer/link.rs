//! Serialize first renders across tabs before a parent session even exists.
//! All subsequent decisions run under the same lock as append and closure.
use super::{clock, ExposureError, Postgres, Row, Tag, Transaction};

pub(super) struct Link {
    key: Tag,
    reject_through: i64,
}

pub(super) async fn open(
    tx: &mut Transaction<'_, Postgres>,
    key: Tag,
    nonce: i64,
    rendered: i64,
) -> Result<(i64, Option<Link>), ExposureError> {
    let lock = i64::from_be_bytes(
        key[..8]
            .try_into()
            .map_err(|_| ExposureError::Unavailable)?,
    );
    sqlx::query("SELECT pg_advisory_xact_lock($1::bigint)")
        .bind(lock)
        .execute(&mut **tx)
        .await
        .map_err(super::super::session_lock_error)?;
    let row = sqlx::query(
        "SELECT s.sid,s.closed_at,s.due_at,l.reject_through
         FROM public.flow_reading_live l JOIN public.flow_reading_sessions s USING(sid)
         WHERE l.link=$1 FOR UPDATE OF s",
    )
    .bind(key.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(super::super::session_lock_error)?;
    let now = clock(tx).await? / 1000;
    let mut reject_through = -1;
    if let Some(row) = row {
        let due: i64 = row.try_get("due_at")?;
        let closed: Option<i64> = row.try_get("closed_at")?;
        if rendered <= row.try_get::<i64, _>("reject_through")? {
            return Err(ExposureError::Forbidden);
        }
        if closed.is_none() && now < due {
            return Ok((row.try_get("sid")?, None));
        }
        reject_through = closed.unwrap_or(due);
        if rendered <= reject_through {
            return Err(ExposureError::Forbidden);
        }
    }
    Ok((
        nonce,
        Some(Link {
            key,
            reject_through,
        }),
    ))
}

impl Link {
    pub(super) async fn save(
        self,
        tx: &mut Transaction<'_, Postgres>,
        sid: i64,
    ) -> Result<(), ExposureError> {
        sqlx::query(
            "INSERT INTO public.flow_reading_live(link,sid,reject_through)
             VALUES($1,$2,$3) ON CONFLICT(link) DO UPDATE SET
               sid=excluded.sid,reject_through=excluded.reject_through,unlink_at=NULL",
        )
        .bind(self.key.as_slice())
        .bind(sid)
        .bind(self.reject_through)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
}
