# apply_specs.py features: a bare tag, the n-th matching statement, and macro parameters
# bound at once (SWAP(b, a) swaps them rather than substituting one into the other).
@define SWAP(a, b) b + a == x
== function A.g
@custom:opaque
== statement A.f /x = /#2
@custom:assert SWAP(b, a)
== statement A.f /x = /#3
@custom:assert true
