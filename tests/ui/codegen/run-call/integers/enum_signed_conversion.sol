//@ codegen-matrix: standard
//@ compile-flags: -Zvalidate-ir=true
//@ run-call-fail: SignedEnumConversion::fromInt8_129 -128 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt8_129 -1 => Panic(0x21)
//@ run-call: SignedEnumConversion::fromInt8_129 0 => 0
//@ run-call: SignedEnumConversion::fromInt8_129 127 => 127
//@ run-call-fail: SignedEnumConversion::fromInt8_256 -128 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt8_256 -1 => Panic(0x21)
//@ run-call: SignedEnumConversion::fromInt8_256 0 => 0
//@ run-call: SignedEnumConversion::fromInt8_256 127 => 127
//@ run-call: SignedEnumConversion::fromUint8_129 0 => 0
//@ run-call: SignedEnumConversion::fromUint8_129 127 => 127
//@ run-call: SignedEnumConversion::fromUint8_129 128 => 128
//@ run-call-fail: SignedEnumConversion::fromUint8_129 129 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromUint8_129 255 => Panic(0x21)
//@ run-call: SignedEnumConversion::fromUint8_256 0 => 0
//@ run-call: SignedEnumConversion::fromUint8_256 128 => 128
//@ run-call: SignedEnumConversion::fromUint8_256 129 => 129
//@ run-call: SignedEnumConversion::fromUint8_256 255 => 255
//@ run-call-fail: SignedEnumConversion::fromInt16_129 -128 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt16_129 -1 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt16_129 -32768 => Panic(0x21)
//@ run-call: SignedEnumConversion::fromInt16_129 0 => 0
//@ run-call: SignedEnumConversion::fromInt16_129 128 => 128
//@ run-call-fail: SignedEnumConversion::fromInt16_129 129 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt16_256 -128 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt16_256 -1 => Panic(0x21)
//@ run-call: SignedEnumConversion::fromInt16_256 0 => 0
//@ run-call: SignedEnumConversion::fromInt16_256 128 => 128
//@ run-call: SignedEnumConversion::fromInt16_256 255 => 255
//@ run-call-fail: SignedEnumConversion::fromInt16_256 256 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt256_129 -128 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt256_129 -1 => Panic(0x21)
//@ run-call: SignedEnumConversion::fromInt256_129 0 => 0
//@ run-call: SignedEnumConversion::fromInt256_129 128 => 128
//@ run-call-fail: SignedEnumConversion::fromInt256_129 129 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt256_256 -128 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::fromInt256_256 -1 => Panic(0x21)
//@ run-call: SignedEnumConversion::fromInt256_256 0 => 0
//@ run-call: SignedEnumConversion::fromInt256_256 255 => 255
//@ run-call-fail: SignedEnumConversion::fromInt256_256 256 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::constNeg128_129 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::constNeg1_256 => Panic(0x21)
//@ run-call: SignedEnumConversion::constPos127_129 => 127
//@ run-call-fail: SignedEnumConversion::computedInt8_129 -64, 64 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::computedInt8_129 0, 1 => Panic(0x21)
//@ run-call: SignedEnumConversion::computedInt8_129 64, -63 => 127
//@ run-call-fail: SignedEnumConversion::computedInt8_256 -100, -28 => Panic(0x21)
//@ run-call-fail: SignedEnumConversion::computedInt8_256 0, -1 => Panic(0x21)
//@ run-call: SignedEnumConversion::computedInt8_256 100, 27 => 127
//@ run-call-fail: SignedEnumConversion::dirtyInt8Neg_129 => Panic(0x21)
//@ run-call: SignedEnumConversion::dirtyInt8Pos_129 => 1

// Negative signed integers must revert with Panic(0x21) when converted to enums,
// including enums with 129..256 variants where int8 two's-complement bit patterns
// 0x80..0xff would otherwise alias valid unsigned variant indices 128..255.
contract SignedEnumConversion {
    enum E129 { V0, V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12, V13, V14, V15, V16, V17, V18, V19, V20, V21, V22, V23, V24, V25, V26, V27, V28, V29, V30, V31, V32, V33, V34, V35, V36, V37, V38, V39, V40, V41, V42, V43, V44, V45, V46, V47, V48, V49, V50, V51, V52, V53, V54, V55, V56, V57, V58, V59, V60, V61, V62, V63, V64, V65, V66, V67, V68, V69, V70, V71, V72, V73, V74, V75, V76, V77, V78, V79, V80, V81, V82, V83, V84, V85, V86, V87, V88, V89, V90, V91, V92, V93, V94, V95, V96, V97, V98, V99, V100, V101, V102, V103, V104, V105, V106, V107, V108, V109, V110, V111, V112, V113, V114, V115, V116, V117, V118, V119, V120, V121, V122, V123, V124, V125, V126, V127, V128 }

    enum E256 { W0, W1, W2, W3, W4, W5, W6, W7, W8, W9, W10, W11, W12, W13, W14, W15, W16, W17, W18, W19, W20, W21, W22, W23, W24, W25, W26, W27, W28, W29, W30, W31, W32, W33, W34, W35, W36, W37, W38, W39, W40, W41, W42, W43, W44, W45, W46, W47, W48, W49, W50, W51, W52, W53, W54, W55, W56, W57, W58, W59, W60, W61, W62, W63, W64, W65, W66, W67, W68, W69, W70, W71, W72, W73, W74, W75, W76, W77, W78, W79, W80, W81, W82, W83, W84, W85, W86, W87, W88, W89, W90, W91, W92, W93, W94, W95, W96, W97, W98, W99, W100, W101, W102, W103, W104, W105, W106, W107, W108, W109, W110, W111, W112, W113, W114, W115, W116, W117, W118, W119, W120, W121, W122, W123, W124, W125, W126, W127, W128, W129, W130, W131, W132, W133, W134, W135, W136, W137, W138, W139, W140, W141, W142, W143, W144, W145, W146, W147, W148, W149, W150, W151, W152, W153, W154, W155, W156, W157, W158, W159, W160, W161, W162, W163, W164, W165, W166, W167, W168, W169, W170, W171, W172, W173, W174, W175, W176, W177, W178, W179, W180, W181, W182, W183, W184, W185, W186, W187, W188, W189, W190, W191, W192, W193, W194, W195, W196, W197, W198, W199, W200, W201, W202, W203, W204, W205, W206, W207, W208, W209, W210, W211, W212, W213, W214, W215, W216, W217, W218, W219, W220, W221, W222, W223, W224, W225, W226, W227, W228, W229, W230, W231, W232, W233, W234, W235, W236, W237, W238, W239, W240, W241, W242, W243, W244, W245, W246, W247, W248, W249, W250, W251, W252, W253, W254, W255 }

    function fromInt8_129(int8 x) external pure returns (E129) {
        return E129(x);
    }

    function fromInt8_256(int8 x) external pure returns (E256) {
        return E256(x);
    }

    function fromUint8_129(uint8 x) external pure returns (E129) {
        return E129(x);
    }

    function fromUint8_256(uint8 x) external pure returns (E256) {
        return E256(x);
    }

    function fromInt16_129(int16 x) external pure returns (E129) {
        return E129(x);
    }

    function fromInt16_256(int16 x) external pure returns (E256) {
        return E256(x);
    }

    function fromInt256_129(int256 x) external pure returns (E129) {
        return E129(x);
    }

    function fromInt256_256(int256 x) external pure returns (E256) {
        return E256(x);
    }

    function constNeg128_129() external pure returns (E129) {
        return E129(int8(-128));
    }

    function constNeg1_256() external pure returns (E256) {
        return E256(int8(-1));
    }

    function constPos127_129() external pure returns (E129) {
        return E129(int8(127));
    }

    function computedInt8_129(int8 a, int8 b) external pure returns (E129) {
        return E129(a - b);
    }

    function computedInt8_256(int8 a, int8 b) external pure returns (E256) {
        return E256(a + b);
    }

    function dirtyInt8Neg_129() external pure returns (E129) {
        int8 x;
        assembly {
            x := 0x180
        }
        return E129(x);
    }

    function dirtyInt8Pos_129() external pure returns (E129) {
        int8 x;
        assembly {
            x := 0x101
        }
        return E129(x);
    }
}
