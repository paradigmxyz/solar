// SPDX-License-Identifier: MIT
// Product bounds for alt/NoMultiplicationOverflow.spec: each overflow flag's numerator is
// bounded by a product of constants once the call has passed its later checks.
pragma solidity ^0.8.0;

library CallsNmoLemmas {
    /// Multiplication is monotone on naturals, stated as an implication so a use can sit at
    /// the flag's own statement while the bounds come from checks later on the path.
    /// @custom:ensures a <= c && b <= d ==> a * b <= c * d
    function mulLe(uint256 a, uint256 b, uint256 c, uint256 d) internal pure {}
}
