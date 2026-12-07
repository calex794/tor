//! Stable B-owned creation command hashes.
//! Existing command keys preserve their hashes if taxonomy is empty.
use crate::services::authoring::NewBook;
use sha2::{Digest, Sha256};

pub(super) fn payload_hash(book: &NewBook) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in [&book.source_identity, &book.target_language, &book.title] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    // Keep old hashes for exact retries created without optional metadata.
    if !book.author_name.is_empty() || !book.genres.is_empty() {
        let genres = book.genres.join("\n");
        for part in [book.author_name.as_str(), genres.as_str()] {
            hasher.update((part.len() as u64).to_be_bytes());
            hasher.update(part.as_bytes());
        }
    }
    // Preserve existing B-01 command digests when taxonomy is absent.
    if !book.tags.is_empty() || !book.fandoms.is_empty() {
        for part in [book.tags.join("\n"), book.fandoms.join("\n")] {
            hasher.update((part.len() as u64).to_be_bytes());
            hasher.update(part.as_bytes());
        }
    }
    // Empty descriptions preserve legacy idempotency hashes.
    if !book.description.is_empty() {
        hasher.update(b"book-description-v1");
        hasher.update((book.description.len() as u64).to_be_bytes());
        hasher.update(book.description.as_bytes());
    }
    if !book.original_title.is_empty()
        || !book.original_language.is_empty()
        || !book.source_url.is_empty()
        || book.release_year.is_some()
        || !book.project_status.is_empty()
        || !book.catalog_section.is_empty()
        || !book.alt_titles.is_empty()
    {
        hasher.update(b"book-registration-v1");
        for part in [
            book.original_title.as_str(),
            book.original_language.as_str(),
            book.source_url.as_str(),
            book.project_status.as_str(),
            book.catalog_section.as_str(),
        ] {
            hasher.update((part.len() as u64).to_be_bytes());
            hasher.update(part.as_bytes());
        }
        hasher.update(book.release_year.unwrap_or(0).to_be_bytes());
        for part in &book.alt_titles {
            hasher.update((part.len() as u64).to_be_bytes());
            hasher.update(part.as_bytes());
        }
    }
    if !book.extra_source_urls.is_empty() {
        hasher.update(b"book-registration-extra-links-v1");
        for url in &book.extra_source_urls {
            hasher.update((url.len() as u64).to_be_bytes());
            hasher.update(url.as_bytes());
        }
    }
    // Legacy forms with no new settings keep the exact existing command digest.
    let settings = &book.creation_settings;
    if settings.team_id.is_some() || settings.schedule.is_some() {
        hasher.update(b"book-creation-settings-v1");
        hasher.update(settings.team_id.unwrap_or(0).to_be_bytes());
        if let Some(schedule) = &settings.schedule {
            hasher.update([1, u8::from(schedule.enabled)]);
            hasher.update(schedule.interval_days.to_be_bytes());
            hasher.update((schedule.publication_times.len() as u64).to_be_bytes());
            for time in &schedule.publication_times {
                hasher.update((time.len() as u64).to_be_bytes());
                hasher.update(time.as_bytes());
            }
        } else {
            hasher.update([0]);
        }
    }
    let guest = settings.guest_reading;
    if guest != tor_contracts::guest_reading::GuestReadingPolicy::default() {
        hasher.update(b"book-creation-guest-reading-v1");
        hasher.update(guest.mode().as_bytes());
        hasher.update(guest.open_through().to_be_bytes());
        hasher.update(guest.preview_percent().to_be_bytes());
    }
    if !settings.project.is_empty() {
        hasher.update(b"book-creation-project-v1");
        for value in settings.project.values() {
            hasher.update((value.len() as u64).to_be_bytes());
            hasher.update(value.as_bytes());
        }
    }
    if !settings.related_book_ids.is_empty() {
        hasher.update(b"book-creation-related-books-v1");
        hasher.update((settings.related_book_ids.len() as u64).to_be_bytes());
        for id in &settings.related_book_ids {
            hasher.update(id.to_be_bytes());
        }
    }
    if let Some(amount) = settings.chapter_price_override_minor {
        hasher.update(b"book-creation-chapter-price-v1");
        hasher.update(amount.to_be_bytes());
    }
    let digest: [u8; 32] = hasher.finalize().into();

    digest
}

pub(super) fn with_schedule_template(
    base: [u8; 32],
    template_revision: i64,
    enabled: bool,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"book-creation-schedule-template-v1");
    hasher.update(base);
    hasher.update(template_revision.to_be_bytes());
    hasher.update([u8::from(enabled)]);
    hasher.finalize().into()
}

pub(super) fn with_volume_discount(base: [u8; 32], percent: i16) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"book-creation-volume-discount-v1");
    hasher.update(base);
    hasher.update(percent.to_be_bytes());
    hasher.finalize().into()
}

/// Preserve the legacy digest when auto-opening is omitted or explicitly Off.
pub(super) fn with_paid_opening(base: [u8; 32], opening: super::PaidOpeningWrite) -> [u8; 32] {
    use super::PaidOpeningWrite;
    let mut hasher = Sha256::new();
    hasher.update(b"book-creation-paid-opening-v1");
    hasher.update(base);
    match opening {
        PaidOpeningWrite::Off => return base,
        PaidOpeningWrite::Inherit => hasher.update([1]),
        PaidOpeningWrite::Override(cadence) => {
            hasher.update([2, u8::from(cadence.enabled)]);
            hasher.update(cadence.chapters_per_slot.to_be_bytes());
            hasher.update(cadence.interval_days.to_be_bytes());
            hasher.update(cadence.moscow_minute.to_be_bytes());
            hasher.update(cadence.configured_cap.to_be_bytes());
        }
    }
    hasher.finalize().into()
}
