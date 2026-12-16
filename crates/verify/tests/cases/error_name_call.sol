// A call of a name some contract declares an error of is a call of the function the caller's
// contract declares of that name, which may call out.
pragma solidity ^0.8.0;

contract Unrelated {
    error Trigger();
}

interface ICallback {
    function set() external;
}

contract T {
    function Trigger() internal {
        ICallback(msg.sender).set();
    }

    /// @custom:ensures true
    function run() external {
        Trigger();
    }
}

contract C {
    uint256 x;

    function set() external {
        x = 1;
    }

    function bad_callback() external {
        T t = new T();
        x = 0;
        t.run();
        /// @custom:assert x == 0
        x = x;
    }
}
