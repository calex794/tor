//! Resolve only the common part of the signed edition paths observed in
//! each UTC slot. Never use text coverage to apportion time.
use super::{ReadingFrame, FRAME_BYTES, SESSION_SLOTS, WINDOW_SLOTS};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Path {
    pub book: i64,
    pub chapter: i64,
    pub edition: i64,
}

impl Path {
    fn common(self, other: Self) -> Self {
        if self.book != other.book {
            Self::default()
        } else if self.chapter != other.chapter {
            Self {
                book: self.book,
                ..Self::default()
            }
        } else if self.edition != other.edition {
            Self { edition: 0, ..self }
        } else {
            self
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub visible: i64,
    pub active: i64,
    pub ambiguous: i64,
    pub ambiguous_active: i64,
}

#[derive(Default)]
struct Window {
    owners: [Option<Path>; 30],
    foreground: u32,
    engaged: u32,
}

#[derive(Default)]
pub struct Session {
    windows: BTreeMap<u64, Window>,
}

pub type Hourly = BTreeMap<(u64, Path), Counts>;

impl Session {
    // At most 97 windows, even for an unaligned 24-hour session.
    // Unknown or deleted editions must participate in the overlap.
    pub fn record(&mut self, path: Option<Path>, frames: &[u8]) -> Option<()> {
        let path = path.unwrap_or_default();
        let (frames, rest) = frames.as_chunks::<FRAME_BYTES>();
        if !rest.is_empty() || frames.is_empty() || frames.len() > 64 {
            return None;
        }
        for bytes in frames {
            let frame = ReadingFrame::decode(bytes)?;
            let (start, mut visible, engaged, _) = frame.parts();
            if visible == 0 {
                continue;
            }
            let window = self.windows.entry(start).or_default();
            window.foreground |= visible;
            window.engaged |= engaged;
            while visible != 0 {
                let owner = window.owners.get_mut(visible.trailing_zeros() as usize)?;
                *owner = Some(owner.map_or(path, |old| old.common(path)));
                visible &= visible - 1;
            }
            if self.windows.len() as u64 > SESSION_SLOTS / WINDOW_SLOTS + 1 {
                return None;
            }
        }
        Some(())
    }

    /// The original site masks are authoritative. A missing receipt is
    /// a gap for the session, never evidence for one of its other books.
    pub fn finish(mut self, canonical: &[(i64, i32, i32)]) -> Option<Hourly> {
        let mut totals = Hourly::new();
        for &(start, foreground, engaged) in canonical {
            let start = u64::try_from(start).ok()?;
            let window = self.windows.remove(&start)?;
            if window.foreground != u32::try_from(foreground).ok()?
                || window.engaged != u32::try_from(engaged).ok()?
            {
                return None;
            }
            // A 15 minute UTC window never straddles an hour.
            let hour = start / 120;
            for (bit, owner) in window.owners.into_iter().enumerate() {
                let Some(path) = owner else { continue };
                let active = i64::from(window.engaged & (1 << bit) != 0);
                let mut key = Path::default();
                for id in [path.book, path.chapter, path.edition] {
                    let row = totals.entry((hour, key)).or_default();
                    row.visible += 1;
                    row.active += active;
                    if id == 0 {
                        row.ambiguous += 1;
                        row.ambiguous_active += active;
                        break;
                    }
                    if key.book == 0 {
                        key.book = id;
                    } else if key.chapter == 0 {
                        key.chapter = id;
                    } else {
                        key.edition = id;
                        let edition = totals.entry((hour, key)).or_default();
                        edition.visible += 1;
                        edition.active += active;
                    }
                }
            }
        }
        self.windows.is_empty().then_some(totals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(book: i64, chapter: i64, edition: i64) -> Path {
        Path {
            book,
            chapter,
            edition,
        }
    }

    #[test]
    fn replay_renewal_multiple_chapters_unknown_and_overlapping_books() {
        let mut session = Session::default();
        for (edition, visible, active) in [
            (Some(path(1, 2, 3)), 31, 1),
            (Some(path(1, 2, 4)), 2, 2),
            (Some(path(1, 5, 6)), 4, 0),
            (Some(path(7, 8, 9)), 8, 8),
            (None, 16, 0),
        ] {
            let bytes = ReadingFrame::new(0, visible, active, 0).unwrap().encode();
            session.record(edition, &bytes).unwrap();
            session.record(edition, &bytes).unwrap();
        }
        let rows = session.finish(&[(0, 31, 11)]).unwrap();
        for (key, visible, active, ambiguous, ambiguous_active) in [
            (Path::default(), 5, 3, 2, 1),
            (path(1, 0, 0), 3, 2, 1, 0),
            (path(1, 2, 0), 2, 2, 1, 1),
            (path(1, 2, 3), 1, 1, 0, 0),
        ] {
            assert_eq!(
                rows[&(0, key)],
                Counts {
                    visible,
                    active,
                    ambiguous,
                    ambiguous_active
                }
            );
        }
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn missing_receipts_fail_closed_and_coverage_alone_adds_no_time() {
        let mut session = Session::default();
        let progress = ReadingFrame::new(0, 0, 0, 65535).unwrap().encode();
        session.record(None, &progress).unwrap();
        assert!(session.finish(&[]).unwrap().is_empty());
        assert!(Session::default().finish(&[(0, 1, 0)]).is_none());
        assert!(Session::default().record(None, &[0; 20]).is_none());
    }

    #[test]
    fn utc_midnight_does_not_depend_on_closure_day() {
        let mut session = Session::default();
        let first = ReadingFrame::new(2850, 1 << 29, 0, 0).unwrap();
        let next = ReadingFrame::new(2880, 1, 1, 0).unwrap();
        for frame in [first, next] {
            session.record(None, &frame.encode()).unwrap();
        }
        let rows = session.finish(&[(2850, 1 << 29, 0), (2880, 1, 1)]).unwrap();
        assert_eq!(rows[&(23, Path::default())].visible, 1);
        assert_eq!(rows[&(24, Path::default())].active, 1);
    }
}
