// A local function pointer named like an error some contract declares is a pointer: calling it
// runs the function it holds, which may call out.
pragma solidity ^0.8.0;

contract Unrelated {
    error Trigger();
}

interface ICallback {
    function set() external;
}

contract T {
    function callback() internal {
        ICallback(msg.sender).set();
    }

    /// @custom:ensures true
    function run() external {
        function() internal Trigger = callback;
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
