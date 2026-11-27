// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;

/// What `--emit-lean-spec` exports by the compiler's names (`snapshots/lean_hir_scope`) is what
/// the verifier proves: an ensures reads the parameter, not a local that shadows it in an inner
/// block, and a base's spec function reads the base's own state.
contract SpecExportScope {
    uint256 n;
    uint256 private m;

    function current() internal view returns (uint256) {
        return m;
    }

    /// @custom:ensures n == a + 1
    function ok_param_shadowed(uint256 a) external {
        {
            uint256 a = 5;
            a = a + 1;
        }
        n = a + 1;
    }

    /// @custom:ensures n == 7
    function bad_param_shadowed(uint256 a) external {
        {
            uint256 a = 5;
            a = a + 1;
        }
        n = a + 1;
    }

    /// @custom:ensures current() == v
    function ok_spec_fn_state(uint256 v) external {
        m = v;
    }

    /// @custom:ensures current() == v
    function bad_spec_fn_state(uint256 v) external {
        n = v;
    }
}
