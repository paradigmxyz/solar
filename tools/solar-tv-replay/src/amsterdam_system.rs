//! Independent execution of Amsterdam's protocol system calls and requests.

use alloy_eips::eip7685::Requests;
use alloy_primitives::{B256, Bytes, KECCAK256_EMPTY, Log, U256, address, b256};
use evm2::{
    BaseEvmTypes, Evm,
    evm::{
        BEACON_ROOTS_ADDRESS, BUILDER_DEPOSIT_REQUEST_ADDRESS, BUILDER_EXIT_REQUEST_ADDRESS,
        CONSOLIDATION_REQUEST_ADDRESS, HISTORY_STORAGE_ADDRESS, SystemTx,
        WITHDRAWAL_REQUEST_ADDRESS,
    },
};

pub(super) fn before_transactions(
    evm: &mut Evm<'_, BaseEvmTypes>,
    beacon: B256,
    parent: B256,
) -> Result<(), String> {
    for (address, hash) in [(BEACON_ROOTS_ADDRESS, beacon), (HISTORY_STORAGE_ADDRESS, parent)] {
        let _ = evm
            .system_call(SystemTx::new(address, Bytes::copy_from_slice(hash.as_slice())))
            .map_err(|error| error.to_string())?
            .commit();
    }
    Ok(())
}

pub(super) fn after_withdrawals(
    evm: &mut Evm<'_, BaseEvmTypes>,
    logs: &[Log],
) -> Result<Option<B256>, String> {
    let Some(deposits) = deposit_payload(logs) else { return Ok(None) };
    let mut requests = Requests::default();
    requests.push_request_with_type(0, deposits);
    for (tag, target) in [
        (1, WITHDRAWAL_REQUEST_ADDRESS),
        (2, CONSOLIDATION_REQUEST_ADDRESS),
        (3, BUILDER_DEPOSIT_REQUEST_ADDRESS),
        (4, BUILDER_EXIT_REQUEST_ADDRESS),
    ] {
        let has_code = evm
            .overlay_db()
            .cache
            .accounts
            .get(&target)
            .and_then(Option::as_ref)
            .is_some_and(|account| account.code_hash != KECCAK256_EMPTY);
        if !has_code {
            return Ok(None);
        }
        let outcome = evm
            .system_call(SystemTx::new(target, Bytes::new()))
            .map_err(|error| error.to_string())?
            .commit();
        if !outcome.status {
            return Ok(None);
        }
        requests.push_request_with_type(tag, outcome.output.iter().copied());
    }
    Ok(Some(requests.requests_hash()))
}

fn deposit_payload(logs: &[Log]) -> Option<Vec<u8>> {
    let mut payload = Vec::new();
    for log in logs {
        if log.address != address!("0x00000000219ab540356cbb839cbe05303d7705fa")
            || log.data.topics().first()
                != Some(&b256!(
                    "0x649bbc62d0e31342afea4e5cd82d4049e7e1ee912fc0889aa790803be39038c5"
                ))
        {
            continue;
        }
        let bytes = &log.data.data;
        if bytes.len() != 576 {
            return None;
        }
        for (index, (offset, length)) in
            [(160, 48), (256, 32), (320, 8), (384, 96), (512, 8)].into_iter().enumerate()
        {
            if U256::from_be_slice(&bytes[index * 32..][..32]) != U256::from(offset)
                || U256::from_be_slice(&bytes[offset..][..32]) != U256::from(length)
            {
                return None;
            }
            payload.extend_from_slice(&bytes[offset + 32..][..length]);
        }
    }
    Some(payload)
}
