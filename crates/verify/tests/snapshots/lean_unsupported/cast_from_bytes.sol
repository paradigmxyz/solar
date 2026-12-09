// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    // expect: conversion from that type not exported
    /// @custom:ensures uint256(b) >= 0
    function f(bytes32 b) external pure {}
}
