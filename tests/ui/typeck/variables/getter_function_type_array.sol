//@ check-pass

uint constant N = 2;

struct S {
    function(uint[N] memory) external f;
    uint x;
}

contract C {
    function(uint[2] memory) external public a;
    mapping(uint => function(uint[N] memory) external) public b;
    function(uint[2] memory) external[] public c;
    S public d;
    mapping(uint => S) public e;
    function() external returns (bytes32[3] memory) public f;
    function(function(uint[2] memory) external) external public g;
}
