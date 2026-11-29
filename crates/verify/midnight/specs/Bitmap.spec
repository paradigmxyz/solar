# Bitmap area (Certora Bitmap.spec, BitmapSummaries.spec, CollateralBitmap.spec).
#
# The rules are relational (two calls compared), so they live as functions of
# harness/BitmapHarness.sol, whose requires and ensures are the rules' requires and
# asserts over UtilsLib's own code. No tag goes on Midnight's sources: UtilsLib's
# setBit, clearBit, msb and countBits stay inlined with their real code everywhere, so
# BitmapSummaries' ghost summaries are not needed (each of their facts is a Bitmap rule
# proved on the code). CollateralBitmap's invariant is a contract tag of
# harness/CollateralBitmapHarness.sol (a Midnight subclass), so it does not burden the
# other areas' runs.
