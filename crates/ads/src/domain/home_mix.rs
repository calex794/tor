//! HOME-03A: weighted selection subject to hard source ceilings and a soft
//! owner ceiling. All candidates must already be authorized and unique by Book.
//! Unknown owners form one conservative, explicitly unknown group.
use super::home_allocation::{draw_ticket, MAX_CANDIDATES, MAX_SLOTS};
use std::collections::BTreeMap;

mod positions;
pub(crate) use positions::allocate_home_configured;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Paid,
    Editorial,
    Organic,
}

impl Source {
    const fn index(self) -> usize {
        match self {
            Self::Paid => 0,
            Self::Editorial => 1,
            Self::Organic => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub book_id: i64,
    pub owner_user_id: Option<i64>,
    pub source: Source,
    pub weight: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub slots: u32,
    pub paid_limit: u32,
    pub editorial_limit: u32,
    pub owner_percent: u32,
    pub owner_gap: u32,
}

impl Policy {
    /// Temporary mixed serving policy pending versioned administrative settings.
    pub const fn mixed_preview() -> Self {
        Self {
            slots: MAX_SLOTS,
            paid_limit: 0,
            editorial_limit: 10,
            owner_percent: 30,
            owner_gap: 2,
        }
    }

    /// Temporary editorial-only adapter for the existing selection port.
    pub const fn editorial_only() -> Self {
        Self {
            slots: MAX_SLOTS,
            paid_limit: 0,
            editorial_limit: MAX_SLOTS,
            owner_percent: 30,
            owner_gap: 2,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Allocation {
    pub indices: Vec<usize>,
    pub requested_owner_cap: u32,
    pub effective_owner_cap: u32,
    pub spacing_relaxations: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixError {
    Limit,
    InvalidPolicy,
    InvalidIdentity,
    DuplicateBook,
    Infeasible,
}

#[derive(Clone, Copy, Default)]
struct OwnerPool {
    counts: [u32; 3],
    capacity: u32,
}

fn contains_source(mask: usize, source: usize) -> bool {
    mask & (1 << source) != 0
}

fn owner_cut(mask: usize, pool: OwnerPool) -> u32 {
    let count = (0..3)
        .filter(|&source| contains_source(mask, source))
        .map(|source| pool.counts[source])
        .sum::<u32>();
    count.min(pool.capacity)
}

// In a flow network source -> 3 source categories -> owner -> sink,
// fix the categories on the source side of a cut. Each owner contributes
// min(owner capacity, incoming eligible candidate count). Enumerating the
// eight category subsets therefore gives the exact maximum feasible fill.
fn cut_capacities(source_caps: &[u32; 3], pools: &[OwnerPool]) -> [u32; 8] {
    std::array::from_fn(|mask| {
        let outside = (0..3)
            .filter(|&source| !contains_source(mask, source))
            .map(|source| source_caps[source])
            .sum::<u32>();
        outside + pools.iter().map(|&pool| owner_cut(mask, pool)).sum::<u32>()
    })
}

fn can_pick(
    source: usize,
    pool: OwnerPool,
    source_caps: &[u32; 3],
    cuts: &[u32; 8],
    still_needed: u32,
) -> bool {
    if source_caps[source] == 0 || pool.capacity == 0 || pool.counts[source] == 0 {
        return false;
    }
    let mut after = pool;
    after.capacity -= 1;
    after.counts[source] -= 1;
    cuts.iter().enumerate().all(|(mask, &cut)| {
        let loss = owner_cut(mask, pool) - owner_cut(mask, after)
            + u32::from(!contains_source(mask, source));
        cut >= still_needed + loss
    })
}

/// Allocate as many unique Books as hard source ceilings permit. Organic can
/// occupy unclaimed slots, but paid/editorial ceilings never relax. The owner
/// ceiling increases only to the minimum feasible value for that target.
/// At each draw a feasibility check prevents greedy selection from forcing
/// an unnecessary relaxation later. Spacing is a preference, not a guarantee
/// of the globally optimal permutation. Weights apply to feasible draws.
pub fn allocate(
    candidates: &[Candidate],
    policy: Policy,
    seed: i64,
) -> Result<Allocation, MixError> {
    allocate_inner(candidates, None, policy, seed, 80)
}

/// Prefer matches on four of every five feasible draws. The fifth is open
/// exploration. Source ceilings, feasible owner cap and spacing come first.
pub fn allocate_relevant(
    candidates: &[Candidate],
    relevant: &[bool],
    policy: Policy,
    seed: i64,
) -> Result<Allocation, MixError> {
    if relevant.len() != candidates.len() || candidates.len() > MAX_CANDIDATES {
        return Err(MixError::Limit);
    }
    let scores = relevant
        .iter()
        .map(|&matched| u8::from(matched))
        .collect::<Vec<_>>();
    allocate_scored(candidates, &scores, policy, seed)
}

/// On personalized draws, choose the strongest feasible interest score before
/// applying campaign/organic lottery weights. Every fifth draw remains open.
pub fn allocate_scored(
    candidates: &[Candidate],
    scores: &[u8],
    policy: Policy,
    seed: i64,
) -> Result<Allocation, MixError> {
    if scores.len() != candidates.len() {
        return Err(MixError::Limit);
    }
    allocate_scored_with_personalization(candidates, scores, policy, seed, 80)
}

fn allocate_scored_with_personalization(
    candidates: &[Candidate],
    scores: &[u8],
    policy: Policy,
    seed: i64,
    personalization_percent: u32,
) -> Result<Allocation, MixError> {
    if scores.len() != candidates.len() {
        return Err(MixError::Limit);
    }
    allocate_inner(
        candidates,
        Some(scores),
        policy,
        seed,
        personalization_percent,
    )
}

fn personalized_draw(draw: u32, percent: u32) -> bool {
    ((draw + 1) * percent).div_ceil(100) > (draw * percent).div_ceil(100)
}

fn allocate_inner(
    candidates: &[Candidate],
    scores: Option<&[u8]>,
    policy: Policy,
    seed: i64,
    personalization_percent: u32,
) -> Result<Allocation, MixError> {
    if candidates.len() > MAX_CANDIDATES || policy.slots > MAX_SLOTS {
        return Err(MixError::Limit);
    }
    if personalization_percent > 100
        || policy.paid_limit > policy.slots
        || policy.editorial_limit > policy.slots
        || !(1..=100).contains(&policy.owner_percent)
        || policy.owner_gap > MAX_SLOTS
    {
        return Err(MixError::InvalidPolicy);
    }
    if candidates
        .iter()
        .any(|c| c.book_id <= 0 || c.owner_user_id.is_some_and(|id| id <= 0))
    {
        return Err(MixError::InvalidIdentity);
    }
    let mut ordered = (0..candidates.len()).collect::<Vec<_>>();
    ordered.sort_unstable_by_key(|&index| candidates[index].book_id);
    if ordered
        .windows(2)
        .any(|pair| candidates[pair[0]].book_id == candidates[pair[1]].book_id)
    {
        return Err(MixError::DuplicateBook);
    }

    let mut source_caps = [policy.paid_limit, policy.editorial_limit, policy.slots];
    let mut groups = BTreeMap::new();
    let mut pools = Vec::<OwnerPool>::new();
    let mut remaining = Vec::new();
    let mut counts = [0_u32; 3];
    for index in ordered {
        let candidate = candidates[index];
        let source = candidate.source.index();
        if candidate.weight == 0 || source_caps[source] == 0 {
            continue;
        }
        let group = *groups.entry(candidate.owner_user_id).or_insert_with(|| {
            pools.push(OwnerPool::default());
            pools.len() - 1
        });
        pools[group].counts[source] += 1;
        counts[source] += 1;
        remaining.push((index, group));
    }

    let target = policy.slots.min(
        counts
            .iter()
            .zip(source_caps)
            .map(|(&count, cap)| count.min(cap))
            .sum(),
    );
    let requested = if target == 0 {
        0
    } else {
        (target * policy.owner_percent / 100).max(1)
    };
    let mut cap = requested;
    loop {
        for pool in &mut pools {
            pool.capacity = cap;
        }
        if cut_capacities(&source_caps, &pools)
            .iter()
            .all(|&cut| cut >= target)
        {
            break;
        }
        if cap == target {
            return Err(MixError::Infeasible);
        }
        cap += 1;
    }

    let mut result = Allocation {
        indices: Vec::new(),
        requested_owner_cap: requested,
        effective_owner_cap: cap,
        spacing_relaxations: 0,
    };
    let mut owner_order = Vec::new();
    for draw in 0..target {
        let cuts = cut_capacities(&source_caps, &pools);
        let mut feasible = remaining
            .iter()
            .copied()
            .filter(|&(index, group)| {
                can_pick(
                    candidates[index].source.index(),
                    pools[group],
                    &source_caps,
                    &cuts,
                    target - draw - 1,
                )
            })
            .collect::<Vec<_>>();
        let spaced = |group| {
            !owner_order
                .iter()
                .rev()
                .take(policy.owner_gap as usize)
                .any(|&recent| recent == group)
        };
        if feasible.iter().any(|&(_, group)| spaced(group)) {
            feasible.retain(|&(_, group)| spaced(group));
        } else {
            result.spacing_relaxations += 1;
        }
        if personalized_draw(draw, personalization_percent)
            && let Some(scores) = scores
        {
            let strongest = feasible
                .iter()
                .map(|&(index, _)| scores[index])
                .max()
                .unwrap_or(0);
            if strongest > 0 {
                feasible.retain(|&(index, _)| scores[index] == strongest);
            }
        }
        let total: u64 = feasible
            .iter()
            .map(|&(index, _)| u64::from(candidates[index].weight))
            .sum();
        if total == 0 {
            return Err(MixError::Infeasible);
        }
        let mut ticket = draw_ticket(seed, draw, total);
        let (index, group) = feasible
            .into_iter()
            .find(|&(index, _)| {
                let weight = u64::from(candidates[index].weight);
                if ticket < weight {
                    true
                } else {
                    ticket -= weight;
                    false
                }
            })
            .ok_or(MixError::Infeasible)?;
        let source = candidates[index].source.index();
        source_caps[source] -= 1;
        pools[group].counts[source] -= 1;
        pools[group].capacity -= 1;
        remaining.retain(|&(other, _)| other != index);
        result.indices.push(index);
        owner_order.push(group);
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
