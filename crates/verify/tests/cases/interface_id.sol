// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;

// `type(I).interfaceId` is the id the compiler computes: the XOR of the selectors of the
// functions the interface itself declares, not those it inherits.

interface IERC165 {
    function supportsInterface(bytes4 interfaceId) external view returns (bool);
}

interface IPair {
    function a() external;
    function b(uint256) external;
}

interface IChild is IPair {
    function c() external;
}

contract C {
    /// @custom:ensures result == 0x01ffc9a7
    function ok_erc165() external pure returns (bytes4) {
        return type(IERC165).interfaceId;
    }

    /// @custom:ensures result == 0xc0e668ec
    function ok_xor() external pure returns (bytes4) {
        return type(IPair).interfaceId;
    }

    /// @custom:ensures result == 0xc3da42b8
    function ok_own_only() external pure returns (bytes4) {
        return type(IChild).interfaceId;
    }

    /// @custom:ensures id == 0x01ffc9a7 ==> result
    /// @custom:ensures id != 0x01ffc9a7 ==> !result
    function ok_supports(bytes4 id) external pure returns (bool) {
        return id == type(IERC165).interfaceId;
    }

    /// @custom:ensures result == 0x01ffc9a8
    function bad_erc165() external pure returns (bytes4) {
        return type(IERC165).interfaceId;
    }

    /// @custom:ensures result == 0xc0e668ec
    function bad_inherited() external pure returns (bytes4) {
        return type(IChild).interfaceId;
    }

    /// @custom:ensures id == type(IERC165).interfaceId ==> result
    /// @custom:ensures id != type(IERC165).interfaceId ==> !result
    function ok_spec_names_interface(bytes4 id) external pure returns (bool) {
        return id == type(IERC165).interfaceId;
    }

    /// @custom:ensures type(IPair).interfaceId == 0xc0e668ec
    /// @custom:ensures type(IChild).interfaceId == 0xc3da42b8
    function ok_spec_value() external pure {}

    /// @custom:ensures result == type(IPair).interfaceId
    function bad_spec_names_other() external pure returns (bytes4) {
        return type(IERC165).interfaceId;
    }

    /// @custom:ensures type(IERC165).interfaceId == 0
    function bad_spec_zero() external pure {}
}
