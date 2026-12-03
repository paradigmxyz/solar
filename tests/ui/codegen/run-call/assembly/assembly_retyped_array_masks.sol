//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: constantIndex [0], [256] => 0
//@ run-call: runtimeIndex [0], [256], 1 => 0
//@ run-call: dynamicIndex [1], [256] => 0
//@ run-call: calleeIndex [0], [256] => 0
//@ run-call: returned [0], [256] => [0, 0]
//@ run-call: returnedFromCallee [0], [256] => [0, 0]
//@ run-call: inlinedIndex [0], [256] => 0

// A memory reference that assembly assigns keeps its own type, whatever object the pointer
// reaches. Its reads may pass the end of a narrower object, so the masks of its elements stay even
// when that object holds only narrow words.

contract AssemblyRetypedArrayMasks {
    function constantIndex(uint8[1] memory a, uint256[1] memory b) external pure returns (uint256) {
        uint8[2] memory x;
        assembly ("memory-safe") { x := a }
        b;
        return x[1];
    }

    function runtimeIndex(uint8[1] memory a, uint256[1] memory b, uint256 i) external pure returns (uint256) {
        uint8[4] memory x;
        assembly ("memory-safe") { x := a }
        b;
        return x[i];
    }

    function dynamicIndex(uint8[1] memory a, uint256[1] memory b) external pure returns (uint256) {
        uint8[] memory x;
        assembly ("memory-safe") { x := a }
        b;
        return x[0];
    }

    function calleeIndex(uint8[1] memory a, uint256[1] memory b) external pure returns (uint256) {
        uint8[2] memory x;
        assembly ("memory-safe") { x := a }
        b;
        return second(x);
    }

    function returned(uint8[1] memory a, uint256[1] memory b) external pure returns (uint8[2] memory x) {
        assembly ("memory-safe") { x := a }
        b;
    }

    function returnedFromCallee(uint8[1] memory a, uint256[1] memory b) external pure returns (uint8[2] memory) {
        b;
        return retype(a);
    }

    function inlinedIndex(uint8[1] memory a, uint256[1] memory b) external pure returns (uint256) {
        b;
        return inlinedRetype(a)[1];
    }

    function second(uint8[2] memory x) internal pure returns (uint256) {
        return x[1];
    }

    function retype(uint8[1] memory a) internal pure returns (uint8[2] memory x) {
        assembly ("memory-safe") { x := a }
    }

    /// @custom:solar-inline always
    function inlinedRetype(uint8[1] memory a) internal pure returns (uint8[2] memory x) {
        assembly ("memory-safe") { x := a }
    }
}
