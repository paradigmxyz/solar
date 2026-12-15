import ERC20Symbolic.SourceModel

namespace Certified.ERC20Symbolic.SourceProof

open SolarTV SolidCore.Refinement SolidCore.Refinement.Generic

set_option Elab.async false
set_option maxRecDepth 100000
set_option maxHeartbeats 6000000

def transferCheck := checkRule 0xa9059cbb 2 transferRule
def approveCheck := checkRule 0x095ea7b3 2 approveRule
def delegatedCheck := checkRule 0x23b872dd 3 delegatedRule
def mintCheck := checkRule 0x40c10f19 2 mintRule
def burnCheck := checkRule 0x9dc29fac 2 burnRule

kernel_rfl transfer_check transferCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq
kernel_rfl approve_check approveCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq
kernel_rfl delegated_check delegatedCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq
kernel_rfl mint_check mintCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq
kernel_rfl burn_check burnCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq

end Certified.ERC20Symbolic.SourceProof
