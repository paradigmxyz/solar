// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// `.code.length`, `.codehash`, and `.balance` (and their inline-assembly equivalents
// `extcodesize`, `extcodehash`, `balance`, `selfbalance`) read the host contract's code epoch
// and balance table when executed inside an internal library function.

library CodeAndBalanceLib {
    function requireHasCode(address target) internal view {
        require(target.code.length != 0);
    }

    function requireHasCodeAsm(address target) internal view {
        uint256 size;
        assembly {
            size := extcodesize(target)
        }
        require(size > 0);
    }

    function readCodeHash(address target) internal view returns (bytes32) {
        return target.codehash;
    }

    function readBalance(address target) internal view returns (uint256) {
        return target.balance;
    }

    function readSelfBalanceAsm() internal view returns (uint256 b) {
        assembly {
            b := selfbalance()
        }
    }
}

interface IPoke {
    function poke() external;
}

contract LibCodeBalance {
    /// @custom:ensures target.code.length > 0
    /// @custom:ensures target != address(0)
    function ok_lib_code_check(address target) external view {
        CodeAndBalanceLib.requireHasCode(target);
    }

    /// @custom:ensures target.code.length > 0
    /// @custom:ensures target != address(0)
    function ok_lib_asm_extcodesize(address target) external view {
        CodeAndBalanceLib.requireHasCodeAsm(target);
    }

    /// @custom:ensures result == target.codehash
    function ok_lib_codehash(address target) external view returns (bytes32) {
        return CodeAndBalanceLib.readCodeHash(target);
    }

    /// @custom:ensures result == target.balance
    function ok_lib_balance(address target) external view returns (uint256) {
        return CodeAndBalanceLib.readBalance(target);
    }

    /// @custom:ensures result == address(this).balance
    function ok_lib_selfbalance() external view returns (uint256) {
        return CodeAndBalanceLib.readSelfBalanceAsm();
    }

    // expect: postcondition not satisfied
    /// @custom:ensures target.code.length > 0
    function bad_no_code_check(address target) external view {
        target;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures target.code.length > 0
    function bad_code_epoch_bumped(address target, IPoke p) external {
        CodeAndBalanceLib.requireHasCode(target);
        p.poke();
    }
}
