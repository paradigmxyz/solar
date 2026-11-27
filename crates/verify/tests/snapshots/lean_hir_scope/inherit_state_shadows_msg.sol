// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A base's spec names `msg.sender`; the derived contract alone declares a variable `msg`. The
// compiler resolves `msg` where the spec is written, in `Base`: the builtin, for `Derived` too.
contract Base {
    address owner;
    // name mode: `msg` names no state variable where the spec is written (in `Base`) but a state variable in `Derived`
    /// @custom:ensures owner == msg.sender
    function f() external { owner = msg.sender; }
}
contract Derived is Base {
    struct S { address sender; }
    S msg;
}
