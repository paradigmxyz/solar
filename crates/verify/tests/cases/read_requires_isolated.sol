// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A read hook's condition is evaluated in the state alone, apart from the code around the read:
// it names only binders and the contract's state variables, ghosts and constants, calls no
// function and reads nothing of the environment, so it adds no fact to the code's own proof.

interface I {
    function f() external view returns (uint256);
}

contract HookCall {
    address target;
    /// @custom:read-requires I(target).f() >= 0
    uint256 secret;

    function setTarget(address a) external {
        target = a;
    }

    // An external call in the condition would assume a nonzero target for the rest of the proof.
    // expect: a @custom:read-requires condition calls no function
    /// @custom:ensures target != address(0)
    function bad_nonzero() external view returns (uint256) {
        return secret;
    }
}

contract HookPointer {
    struct S {
        uint256 x;
    }

    S p;
    mapping(uint256 => S) m;
    /// @custom:read-requires p.x > 0
    uint256 secret;

    function setM(uint256 v) external {
        m[0].x = v;
    }

    function setSecret(uint256 v) external {
        secret = v;
    }

    // The condition reads state `p`, never the storage pointer of that name.
    // expect: read-requires does not hold at this read
    function bad_ptr() external view returns (uint256) {
        S storage p = m[0];
        require(p.x > 0);
        return secret;
    }
}

contract HookLocal {
    /// @custom:read-requires flag
    uint256 s;

    function setS(uint256 v) external {
        s = v;
    }

    // `flag` is no state variable: the parameter of that name is not what the condition means.
    // expect: names only binders and the contract's state variables, ghosts and constants, not `flag`
    function bad_local(bool flag) external view returns (uint256) {
        require(flag);
        return s;
    }
}

contract HookEnv {
    address owner;
    /// @custom:read-requires msg.sender == owner
    uint256 s;

    function setS(uint256 v) external {
        s = v;
    }

    function setOwner(address o) external {
        owner = o;
    }

    // expect: names only binders and the contract's state variables, ghosts and constants, not `msg`
    function refused_env() external view returns (uint256) {
        require(msg.sender == owner);
        return s;
    }
}

contract HookFragment {
    uint256 constant LIMIT = 100;
    mapping(bytes32 => address) owners;
    bool live;
    /// @custom:read-requires bytes32 id :: owners[id] != address(0) && (live ==> uint256(LIMIT) > 0)
    mapping(bytes32 => uint256) amounts;

    function open(bytes32 id) external {
        require(msg.sender != address(0));
        owners[id] = msg.sender;
    }

    function setLive(bool b) external {
        live = b;
    }

    function ok_read(bytes32 id) external view returns (uint256) {
        require(owners[id] != address(0));
        return amounts[id];
    }

    // expect: read-requires does not hold at this read
    function bad_read(bytes32 id) external view returns (uint256) {
        return amounts[id];
    }
}
