pragma solidity ^0.8.20;
// A storage argument is modelled as a copy: a callee that also reaches the storage it names by
// another name is refused. The callee's own names are not the caller's: a parameter that only
// shares the argument's name reaches nothing, and an overload of another arity is another
// function.
contract StorageArgReach {
    uint256[] data;

    function _len(uint256[] storage _data) internal view returns (uint256) {
        return _len(_data, 0);
    }

    function _len(uint256[] storage _data, uint256 extra) private view returns (uint256) {
        return _data.length + extra;
    }

    // Shares the name `_len` with the overloads above, and reads `data` directly.
    function _len(uint256 extra) private view returns (uint256) {
        return data.length + extra;
    }

    /// @custom:ensures result == data.length
    function ok_len() external view returns (uint256 result) {
        return _len(data);
    }

    function _both(uint256[] storage p) internal {
        p.push(1);
        data.push(2);
    }

    // `q` may be `data`, which `_both` also writes by name: with copies this would prove a
    // length that the call with `q` = `data` does not leave.
    // expect: reaches storage it also gets as a storage argument
    /// @custom:ensures data.length == old(data.length) + 1
    function bad_unknown_target(uint256[] storage q) internal {
        require(data.length < 100);
        _both(q);
    }
}
