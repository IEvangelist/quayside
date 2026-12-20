//! What an answer used, from the runtime's `assistant.usage` events: one per model call, so a turn
//! that used tools adds up several. Tokens come from every provider that reports them (Copilot,
//! and an OpenAI-compatible server's `usage`); a cost only from Copilot's own billing, and only
//! when every call in the turn reported one, since a missing charge isn't a zero charge.

use serde::Serialize;
use serde_json::Value;

/// Copilot reports charges in nano-AIU; a billion make one AI credit.
const NANO_PER_CREDIT: f64 = 1_000_000_000.0;

#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// AI credits Copilot charged, when it reported a charge for every call.
    pub credits: Option<f64>,
}

/// One turn's calls, added up as they arrive.
#[derive(Default, Debug)]
pub struct Tally {
    calls: u32,
    reported: u32,
    input: u64,
    output: u64,
    priced: u32,
    nano: f64,
}

fn count(data: &Value, key: &str) -> Option<u64> {
    data.get(key).and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0).map(|n| n as u64)
}

impl Tally {
    /// Adds one `assistant.usage` event's data.
    pub fn add(&mut self, data: &Value) {
        self.calls += 1;
        let (input, output) = (count(data, "inputTokens"), count(data, "outputTokens"));
        if input.is_some() || output.is_some() {
            self.reported += 1;
            self.input += input.unwrap_or(0);
            self.output += output.unwrap_or(0);
        }
        let unavailable = data.get("aiCreditsStatus").and_then(Value::as_str) == Some("unavailable");
        let charge = data.get("copilotUsage").and_then(|u| u.get("totalNanoAiu")).and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0);
        if let Some(nano) = charge.filter(|_| !unavailable) {
            self.priced += 1;
            self.nano += nano;
        }
    }

    /// The turn's usage, or `None` when no call reported any tokens.
    pub fn usage(&self) -> Option<Usage> {
        if self.reported == 0 || self.input + self.output == 0 {
            return None;
        }
        let credits = (self.priced == self.calls).then_some(self.nano / NANO_PER_CREDIT);
        Some(Usage { input_tokens: self.input, output_tokens: self.output, credits })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tally(events: &[Value]) -> Option<Usage> {
        let mut t = Tally::default();
        events.iter().for_each(|e| t.add(e));
        t.usage()
    }

    #[test]
    fn calls_in_a_turn_add_up() {
        let calls = [json!({"model":"llama3.2","inputTokens":1200,"outputTokens":40}), json!({"model":"llama3.2","inputTokens":1500.0,"outputTokens":300})];
        assert_eq!(tally(&calls), Some(Usage { input_tokens: 2700, output_tokens: 340, credits: None }), "no charge reported, so no cost");
    }

    #[test]
    fn copilot_charges_show_only_when_every_call_has_one() {
        let charged =
            |nano: f64| json!({"model":"gpt-5","inputTokens":100,"outputTokens":10,"aiCreditsStatus":"complete","copilotUsage":{"totalNanoAiu":nano}});
        assert_eq!(tally(&[charged(20_000_000.0), charged(5_000_000.0)]).unwrap().credits, Some(0.025));
        assert_eq!(tally(&[charged(0.0)]).unwrap().credits, Some(0.0), "an explicit zero is a real zero");
        assert_eq!(tally(&[charged(20_000_000.0), json!({"inputTokens":100,"outputTokens":10})]).unwrap().credits, None, "a call without a charge isn't free");
        let unavailable = json!({"inputTokens":100,"outputTokens":10,"aiCreditsStatus":"unavailable","copilotUsage":{"totalNanoAiu":0}});
        assert_eq!(tally(&[unavailable]).unwrap().credits, None);
    }

    #[test]
    fn unknown_usage_stays_hidden() {
        assert_eq!(tally(&[]), None);
        assert_eq!(tally(&[json!({"model":"m"})]), None, "a call without token counts");
        assert_eq!(tally(&[json!({"inputTokens":0,"outputTokens":0})]), None);
        assert_eq!(tally(&[json!({"inputTokens":-5,"outputTokens":"many"})]), None, "nonsense isn't counted");
    }
}
