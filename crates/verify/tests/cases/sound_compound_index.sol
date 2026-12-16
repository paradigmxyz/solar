pragma solidity ^0.8.20;

contract CompoundIndex {
    mapping(uint256 => uint256) map;
    mapping(uint256 => mapping(uint256 => uint256)) nested;
    uint256[2] arr;

    /// The wrapped i is evaluated once: the write goes to key 0, not 1.
    /// @custom:requires map[0] == 0 && map[1] == 0
    /// @custom:ensures map[0] == 0
    function bad_map() external returns (uint256 i) {
        map[i++] += 1;
    }

    /// @custom:requires map[0] == 0 && map[1] == 0
    /// @custom:ensures map[0] == 1 && map[1] == 0 && i == 1
    function ok_map() external returns (uint256 i) {
        map[i++] += 1;
    }

    /// @custom:requires nested[0][0] == 0 && nested[1][1] == 0
    /// @custom:ensures nested[0][0] == 0
    function bad_nested() external returns (uint256 i, uint256 j) {
        nested[i++][j++] += 1;
    }

    /// @custom:requires nested[0][0] == 0 && nested[1][1] == 0
    /// @custom:ensures nested[0][0] == 1 && nested[1][1] == 0 && i == 1 && j == 1
    function ok_nested() external returns (uint256 i, uint256 j) {
        nested[i++][j++] += 1;
    }

    /// @custom:requires arr[0] == 0 && arr[1] == 0
    /// @custom:ensures arr[0] == 0
    function bad_arr() external returns (uint256 i) {
        arr[i++] += 1;
    }

    /// @custom:requires arr[0] == 0 && arr[1] == 0
    /// @custom:ensures arr[0] == 1 && arr[1] == 0 && i == 1
    function ok_arr() external returns (uint256 i) {
        arr[i++] += 1;
    }

    /// The RHS runs before the lvalue is read: i=5 picks key 5 for the read, write and return.
    /// @custom:requires map[0] == 1 && map[1] == 2 && map[5] == 0
    /// @custom:ensures map[5] == 5 && map[0] == 1 && map[1] == 2 && i == 6
    function ok_rhs_index() external returns (uint256 i) {
        map[i++] += (i = 5);
    }

    /// The RHS write is seen by the lvalue read.
    /// @custom:requires map[0] == 1
    /// @custom:ensures map[0] == 20 && r == 20
    function ok_rhs_value() external returns (uint256 r) {
        r = (map[0] += (map[0] = 10));
    }

    /// @custom:requires map[0] == 1 && map[1] == 2 && map[5] == 0
    /// @custom:ensures map[0] == 6 && i == 5
    function bad_rhs_index() external returns (uint256 i) {
        map[i++] += (i = 5);
    }

    /// @custom:requires map[0] == 5 && map[1] == 3
    /// @custom:ensures map[0] == 5
    function bad_postinc() external returns (uint256 i) {
        map[i++]++;
    }

    /// @custom:requires map[0] == 5 && map[1] == 3
    /// @custom:ensures map[0] == 6 && map[1] == 3 && i == 1
    function ok_postinc() external returns (uint256 i) {
        map[i++]++;
    }

    /// @custom:requires map[0] == 5 && map[1] == 3
    /// @custom:ensures map[0] == 5
    function bad_delete() external returns (uint256 i) {
        delete map[i++];
    }

    /// @custom:requires map[0] == 5 && map[1] == 3
    /// @custom:ensures map[0] == 0 && map[1] == 3 && i == 1
    function ok_delete() external returns (uint256 i) {
        delete map[i++];
    }
}
