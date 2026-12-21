// A struct named require: require(false) constructs it and does not revert, so the call is no
// builtin require.
pragma solidity ^0.8.0;

contract StructRequire {
    struct require {
        bool b;
    }

    function bad_struct() public pure {
        require(false);
        assert(false);
    }
}
