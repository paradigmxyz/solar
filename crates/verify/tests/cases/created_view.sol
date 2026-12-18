// A call that writes the storage of a contract this function created changes what view calls of
// it answer.
contract Store {
    uint256 y;

    function setY(uint256 v) external {
        y = v;
    }

    function getY() external view returns (uint256) {
        return y;
    }
}

contract Creator {
    /// @custom:ensures a == b
    function bad_same_answer() public returns (uint256 a, uint256 b) {
        Store k = new Store();
        a = k.getY();
        k.setY(3);
        b = k.getY();
    }

    /// @custom:ensures a == b
    function bad_created_view(uint256 v) public returns (uint256 a, uint256 b) {
        Store k = new Store();
        k.setY(v);
        a = k.getY();
        k.setY(v + 1);
        b = k.getY();
    }
}
