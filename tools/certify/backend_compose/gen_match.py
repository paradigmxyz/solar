#!/usr/bin/env python3
"""Retarget the backend's generated MIR path proofs (ModelPaths.lean) at the driver's stage0.

The backend proves, per path, what the first lowered MIR module translated from the
solar-tv capture (stage) returns on every call. This writes the same path proofs for the
module the certification driver exported (-Zemit-lean-stages, stage0) and proves the two
modules give the same result view on every call. Nothing is trusted from the copy: the kernel
rechecks every proof against stage0.
"""

import pathlib
import re
import sys

paths, stage0, out = pathlib.Path(sys.argv[1]), sys.argv[2], pathlib.Path(sys.argv[3])
src = paths.read_text()
head = src[: src.index("\ntheorem ")]
head = head.replace("import ModelSteps", "import ModelAdapters\nimport " + sys.argv[4])
body = src[
    src.index("noncomputable def sourceResult") : src.index("\ntheorem eth_adapter")
]
renames = {
    r"\bsourceResult\b": "sourceResultS0",
    r"\bresult_of_checked\b": "resultOfCheckedS0",
    r"\bmir_adapter\b": "mirAdapterS0",
    r"\bmirPath(\d+)\b": r"mirPathS0_\1",
}
for pattern, repl in renames.items():
    body = re.sub(pattern, repl, body)
simp_old = re.compile(
    r"stage, Mir\.translate, Mir\.function, Mir\.block, Mir\.instruction, Mir\.terminator,\s+"
    r"Mir\.operand, functions, entry, "
)
count = len(simp_old.findall(body))
body = simp_old.sub(stage0 + ", ", body)
body = re.sub(r"\bstage\.run\b", f"({stage0}).run", body)
body = re.sub(r"(moduleLayer(?:\.Ends)? oracle) stage \(", r"\1 " + stage0 + " (", body)
assert not re.search(r"\bstage\b", body), "an unreplaced reference to stage"
tail = f"""
/-- The driver's first lowered MIR (§stage0§) and the backend's (§stage§, translated from the
solar-tv capture) have the same result view on every call. -/
theorem stage_match (msg : Message .dencun) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) (journal : Journal) :
    (SolarTV.Machine.Layer.result SolarTV.MIR.Lowered.moduleLayer oracle {stage0}
        (callOf msg storage)).map mirStateView =
      (sourceResult msg oracle storage).map mirStateView :=
  (mirAdapterS0 msg oracle storage journal).trans (mir_adapter msg oracle storage journal).symm

#print axioms mirAdapterS0
#print axioms stage_match
end BackendAdapter
""".replace("§", "\x60")
out.write_text(head + "\n\n" + body + tail)
print(f"retargeted {count} simp sets")
