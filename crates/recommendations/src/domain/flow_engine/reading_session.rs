//! Isolated reading-session evidence model. No production identity or runtime wiring.
pub mod attribution;
pub mod grant;
pub mod transport;

pub const SLOT_SECONDS: u64 = 30;
pub const WINDOW_SLOTS: u64 = 30;
pub const SESSION_SLOTS: u64 = 24 * 60 * 60 / SLOT_SECONDS;
pub const FRAME_BYTES: usize = 19;
const VERSION: u8 = 1;
const SLOT_MASK: u32 = (1 << WINDOW_SLOTS) - 1;

/// Absolute UTC slot index, aligned to a fifteen-minute window. Only completed
/// slots may be admitted. Progress is scoped to one immutable chapter edition
/// by the trusted caller, not by the untrusted payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadingFrame {
    start_slot: u64,
    foreground: u32,
    engaged: u32,
    segments: u16,
}

impl ReadingFrame {
    pub fn new(start_slot: u64, foreground: u32, engaged: u32, segments: u16) -> Option<Self> {
        if !start_slot.is_multiple_of(WINDOW_SLOTS)
            || start_slot.checked_add(WINDOW_SLOTS - 1).is_none()
            || foreground & !SLOT_MASK != 0
            || engaged & !foreground != 0
            || (foreground == 0 && segments == 0)
        {
            return None;
        }
        Some(Self {
            start_slot,
            foreground,
            engaged,
            segments,
        })
    }

    pub fn encode(self) -> [u8; FRAME_BYTES] {
        let mut bytes = [0; FRAME_BYTES];
        bytes[0] = VERSION;
        bytes[1..9].copy_from_slice(&self.start_slot.to_le_bytes());
        bytes[9..13].copy_from_slice(&self.foreground.to_le_bytes());
        bytes[13..17].copy_from_slice(&self.engaged.to_le_bytes());
        bytes[17..19].copy_from_slice(&self.segments.to_le_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != FRAME_BYTES || bytes[0] != VERSION {
            return None;
        }
        Self::new(
            u64::from_le_bytes(bytes[1..9].try_into().ok()?),
            u32::from_le_bytes(bytes[9..13].try_into().ok()?),
            u32::from_le_bytes(bytes[13..17].try_into().ok()?),
            u16::from_le_bytes(bytes[17..19].try_into().ok()?),
        )
    }

    /// Canonical window and masks for a trusted projection adapter.
    pub fn parts(self) -> (u64, u32, u32, u16) {
        (
            self.start_slot,
            self.foreground,
            self.engaged,
            self.segments,
        )
    }

    /// The caller must merge this only within the authenticated edition scope.
    pub fn segments(self) -> u16 {
        self.segments
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ActivityDelta {
    pub foreground_slots: u32,
    pub engaged_slots: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergeError {
    OutsideSession,
    FutureSlot,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ActivityWindow {
    start_slot: u64,
    foreground: u32,
    engaged: u32,
}

/// Sparse, bounded state for one already-authorized session. At most 97
/// occupied windows even for an unaligned 24-hour session; empty windows
/// allocate nothing. The same completed UTC slot counts once across tabs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionActivity {
    first_slot: u64,
    end_exclusive: u64,
    windows: Vec<ActivityWindow>,
}

impl SessionActivity {
    pub fn new(first_slot: u64) -> Option<Self> {
        Some(Self {
            first_slot,
            end_exclusive: first_slot.checked_add(SESSION_SLOTS)?,
            windows: Vec::new(),
        })
    }

    /// Merge time claims only. Progress has independent edition scope.
    /// The caller must verify the witness, session membership, admission
    /// horizon and epoch before calling. completed_before is server-derived.
    pub fn merge(
        &mut self,
        frame: ReadingFrame,
        completed_before: u64,
    ) -> Result<ActivityDelta, MergeError> {
        if frame.foreground == 0 {
            return Ok(ActivityDelta::default());
        }
        let first = frame.start_slot + u64::from(frame.foreground.trailing_zeros());
        let last = frame.start_slot + u64::from(31 - frame.foreground.leading_zeros());
        if first < self.first_slot || last >= self.end_exclusive {
            return Err(MergeError::OutsideSession);
        }
        if last >= completed_before {
            return Err(MergeError::FutureSlot);
        }
        let index = match self
            .windows
            .binary_search_by_key(&frame.start_slot, |window| window.start_slot)
        {
            Ok(index) => index,
            Err(index) => {
                self.windows.insert(
                    index,
                    ActivityWindow {
                        start_slot: frame.start_slot,
                        foreground: 0,
                        engaged: 0,
                    },
                );
                index
            }
        };
        let window = &mut self.windows[index];
        let delta = ActivityDelta {
            foreground_slots: (frame.foreground & !window.foreground).count_ones(),
            engaged_slots: (frame.engaged & !window.engaged).count_ones(),
        };
        window.foreground |= frame.foreground;
        window.engaged |= frame.engaged;
        Ok(delta)
    }

    pub fn totals(&self) -> ActivityDelta {
        self.windows
            .iter()
            .fold(ActivityDelta::default(), |mut total, window| {
                total.foreground_slots += window.foreground.count_ones();
                total.engaged_slots += window.engaged.count_ones();
                total
            })
    }

    pub fn window_count(&self) -> usize {
        self.windows.len()
    }
}

/// Candidate browser scheduling policy; not a claim of actual attention.
/// Start over on activity. Idle transmission is capped at five minutes.
/// Do not send an idle heartbeat if there is no new evidence.
pub fn next_delay_seconds(idle_steps: u32) -> u64 {
    match idle_steps {
        0 => 30,
        1 => 60,
        2 => 120,
        3 => 240,
        _ => 300,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(start: u64, foreground: u32, engaged: u32) -> ReadingFrame {
        ReadingFrame::new(start, foreground, engaged, 0).unwrap()
    }

    #[test]
    fn canonical_wire_and_malformed_inputs() {
        let sample = ReadingFrame::new(30, 5, 1, 0x8001).unwrap();
        let golden = [1, 30, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 1, 0, 0, 0, 1, 128];
        assert_eq!(sample.encode(), golden);
        assert_eq!(ReadingFrame::decode(&golden), Some(sample));
        assert_eq!(sample.segments(), 0x8001);
        assert!(ReadingFrame::decode(&golden[..18]).is_none());
        let mut invalid = golden;
        invalid[0] = 2;
        assert!(ReadingFrame::decode(&invalid).is_none());
        assert!(ReadingFrame::new(29, 1, 1, 0).is_none());
        assert!(ReadingFrame::new(30, 1 << 30, 0, 0).is_none());
        assert!(ReadingFrame::new(30, 1, 2, 0).is_none());
        assert!(ReadingFrame::new(30, 0, 0, 0).is_none());
        assert!(ReadingFrame::new(u64::MAX - u64::MAX % WINDOW_SLOTS, 1, 0, 0).is_none());
    }

    #[test]
    fn duplicate_tabs_and_later_evidence_count_once() {
        let mut state = SessionActivity::new(0).unwrap();
        let a = frame(0, 0b111, 0b001);
        let b = frame(0, 0b110, 0b110);
        assert_eq!(state.merge(a, 30).unwrap().foreground_slots, 3);
        assert_eq!(state.merge(a, 30), Ok(ActivityDelta::default()));
        assert_eq!(
            state.merge(b, 30),
            Ok(ActivityDelta {
                foreground_slots: 0,
                engaged_slots: 2,
            })
        );
        assert_eq!(
            state.totals(),
            ActivityDelta {
                foreground_slots: 3,
                engaged_slots: 3,
            }
        );
        let mut reversed = SessionActivity::new(0).unwrap();
        reversed.merge(b, 30).unwrap();
        reversed.merge(a, 30).unwrap();
        assert_eq!(state, reversed);
    }

    #[test]
    fn delayed_windows_and_progress_only() {
        let mut state = SessionActivity::new(29).unwrap();
        state.merge(frame(60, 1, 1), 90).unwrap();
        state.merge(frame(0, 1 << 29, 0), 90).unwrap();
        state.merge(frame(30, 3, 1), 90).unwrap();
        let progress = ReadingFrame::new(30, 0, 0, 0x80).unwrap();
        assert_eq!(state.merge(progress, 90), Ok(ActivityDelta::default()));
        assert_eq!(state.window_count(), 3);
        assert_eq!(state.totals().foreground_slots, 4);
        assert_eq!(state.totals().engaged_slots, 2);
    }

    #[test]
    fn invalid_admission_is_atomic_and_session_is_bounded() {
        let mut state = SessionActivity::new(29).unwrap();
        let empty = state.clone();
        assert_eq!(
            state.merge(frame(0, 1 | (1 << 29), 0), 30),
            Err(MergeError::OutsideSession)
        );
        assert_eq!(
            state.merge(frame(30, 1, 1), 30),
            Err(MergeError::FutureSlot)
        );
        assert_eq!(state, empty);
        let end = 29 + SESSION_SLOTS;
        for slot in 29..end {
            let start = slot / WINDOW_SLOTS * WINDOW_SLOTS;
            let bit = 1 << (slot - start);
            state.merge(frame(start, bit, bit), end).unwrap();
        }
        assert_eq!(state.window_count(), 97);
        assert_eq!(u64::from(state.totals().foreground_slots), SESSION_SLOTS);
        assert_eq!(
            state.merge(frame(2880, 1 << 29, 0), end + 1),
            Err(MergeError::OutsideSession)
        );
        assert!(SessionActivity::new(u64::MAX).is_none());
    }

    #[test]
    fn sparse_merge_matches_independent_slot_oracle() {
        let mut state = SessionActivity::new(0).unwrap();
        let mut foreground = [false; 2880];
        let mut engaged = [false; 2880];
        for i in (0_usize..2000).rev() {
            let window = (i * 17) % 96;
            let index = (i * 13 + i / 7) % 30;
            let bit = 1 << index;
            let active = if i % 3 == 0 { bit } else { 0 };
            let sample = frame((window * 30) as u64, bit, active);
            state.merge(sample, SESSION_SLOTS).unwrap();
            state.merge(sample, SESSION_SLOTS).unwrap();
            foreground[window * 30 + index] = true;
            engaged[window * 30 + index] |= active != 0;
        }
        assert_eq!(
            state.totals().foreground_slots as usize,
            foreground.iter().filter(|&&slot| slot).count()
        );
        assert_eq!(
            state.totals().engaged_slots as usize,
            engaged.iter().filter(|&&slot| slot).count()
        );
    }

    #[test]
    fn adaptive_schedule_is_bounded() {
        assert_eq!(
            [0, 1, 2, 3, 4, u32::MAX].map(next_delay_seconds),
            [30, 60, 120, 240, 300, 300]
        );
    }
}
