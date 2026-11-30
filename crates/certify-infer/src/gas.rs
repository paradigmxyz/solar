//! The gas bound of the loop checker (`gasBoundL`) and its memory term.

use alloy_primitives::aliases::U512;

/// The gas the checker budgets per item: an SSTORE's highest cost.
pub const ITEM: u64 = 22100;

/// The memory expansion cost of `top` bytes: `3 w + w^2 / 512` with `w = top / 32`.
pub fn memory_cost(top: U512) -> U512 {
    let w = top / U512::from(32u8);
    U512::from(3u8) * w + w * w / U512::from(512u16)
}

/// `gasBoundL`: `22100 * fuel * max(costs) + memory`, the bound of a run of `fuel` blocks.
pub fn gas_bound(fuel: U512, costs: &[u64], top: U512) -> U512 {
    let bmax = costs.iter().copied().max().unwrap_or(0);
    U512::from(ITEM) * fuel * U512::from(bmax) + memory_cost(top)
}
