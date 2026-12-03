//! Generated from Codama event nodes by `mise run gen`.
use crate::types::{AgentRegistered, PaymentExecuted};
use borsh::BorshDeserialize;

const AGENT_REGISTERED: [u8; 8] = [191, 78, 217, 54, 232, 100, 189, 85];
const PAYMENT_EXECUTED: [u8; 8] = [153, 165, 141, 18, 246, 20, 204, 227];

#[derive(Debug)]
pub enum Event {
    AgentRegistered(AgentRegistered),
    PaymentExecuted(PaymentExecuted),
}

pub fn decode(bytes: &[u8]) -> std::io::Result<Option<Event>> {
    let Some((discriminator, payload)) = bytes.split_first_chunk::<8>() else {
        return Ok(None);
    };
    match *discriminator {
        AGENT_REGISTERED => AgentRegistered::try_from_slice(payload)
            .map(Event::AgentRegistered)
            .map(Some),
        PAYMENT_EXECUTED => PaymentExecuted::try_from_slice(payload)
            .map(Event::PaymentExecuted)
            .map(Some),
        _ => Ok(None),
    }
}
