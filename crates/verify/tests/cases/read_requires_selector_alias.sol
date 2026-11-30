// The selector of a function a field holds reads what holds the field: through a storage
// pointer too, also one named like a contract. A function named outright, such as this.f, keeps
// the constant of its name.
pragma solidity ^0.8.20;

contract Other {}

contract SelectorAlias {
    struct S {
        function() external returns (uint256) ptr;
    }

    /// @custom:read-requires false
    S internal secret;

    function f() external pure returns (uint256) {
        return 1;
    }

    // expect: read-requires does not hold at this read
    function bad_alias_named_like_contract() external view returns (bytes4) {
        S storage Other = secret;
        return Other.ptr.selector;
    }

    // expect: read-requires does not hold at this read
    function bad_alias() external view returns (bytes4) {
        S storage local = secret;
        return local.ptr.selector;
    }

    /// @custom:ensures result == this.f.selector
    function ok_this_selector() external pure returns (bytes4 result) {
        return this.f.selector;
    }
}
