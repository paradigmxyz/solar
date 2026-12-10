// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Concrete 4-byte keccak256 ABI selectors for `.selector` expressions (including structs, arrays,
// enums, UDVTs, and contract/interface parameters), allowing exact value and distinctness proofs.

type Packed is uint24;

interface IToken {
    enum Mode {
        A,
        B
    }

    struct Config {
        uint256 target;
        uint128 rate;
    }

    function transfer(address to, uint256 amount) external returns (bool);
    function approve(address spender, uint256 amount) external returns (bool);
    function setConfig(Config calldata cfg, Mode mode, Packed p, bytes calldata data) external;
    function setBatch(uint256[2] calldata xs, string calldata label) external;
}

contract Selectors {
    // keccak256("transfer(address,uint256)")[0..4] = 0xa9059cbb
    // keccak256("approve(address,uint256)")[0..4]  = 0x095ea7b3
    /// @custom:ensures result == bytes4(0xa9059cbb)
    function ok_transfer_value() external pure returns (bytes4) {
        return IToken.transfer.selector;
    }

    /// @custom:ensures IToken.transfer.selector != IToken.approve.selector
    /// @custom:ensures IToken.transfer.selector == bytes4(0xa9059cbb)
    /// @custom:ensures IToken.approve.selector == bytes4(0x095ea7b3)
    function ok_distinct_and_exact() external pure {}

    // keccak256("setConfig((uint256,uint128),uint8,uint24,bytes)")[0..4]
    /// @custom:ensures IToken.setConfig.selector != IToken.transfer.selector
    /// @custom:ensures IToken.setConfig.selector != bytes4(0)
    /// @custom:ensures IToken.setBatch.selector != IToken.setConfig.selector
    function ok_struct_enum_udvt_array() external pure {}

    /// @custom:ensures this.ok_transfer_value.selector != this.ok_distinct_and_exact.selector
    function ok_this_selector() external view {}

    /// @custom:ensures t.transfer.selector == bytes4(0xa9059cbb)
    function ok_instance_selector(IToken t) external pure {
        t;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures IToken.transfer.selector == bytes4(0x095ea7b3)
    function bad_wrong_selector_value() external pure {}

    // expect: postcondition not satisfied
    /// @custom:ensures IToken.transfer.selector == IToken.approve.selector
    function bad_equal_distinct_selectors() external pure {}
}
