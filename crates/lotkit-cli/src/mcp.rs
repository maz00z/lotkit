use crate::{
    CliError, InputFormat, ParcelMethodArg, ReplayParams, build_tax_report_json,
    build_verify_report, execute_what_if, load_and_replay, redact::Redactor,
};
use chrono::NaiveDate;
use lotkit_core::types::{ParcelMethod, WhatIfSellRequest};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::str::FromStr;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "lotkit";
const SERVER_VERSION: &str = "0.1.0";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

impl JsonRpcResponse {
    fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    fn err(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

pub(crate) fn run_stdio_server<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
) -> Result<(), CliError> {
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = handle_line(trimmed) {
            serde_json::to_writer(&mut writer, &response)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

fn handle_line(raw: &str) -> Option<JsonRpcResponse> {
    let req: JsonRpcRequest = match serde_json::from_str(raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            return Some(JsonRpcResponse::err(
                Value::Null,
                -32700,
                format!("parse error: {err}"),
            ));
        }
    };

    let id = req.id?;

    let response = match req.method.as_str() {
        "initialize" => JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION
                }
            }),
        ),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => JsonRpcResponse::ok(id, tools_list_payload()),
        "tools/call" => JsonRpcResponse::ok(id, handle_tools_call(&req.params)),
        other => JsonRpcResponse::err(id, -32601, format!("method not found: {other}")),
    };
    Some(response)
}

fn tools_list_payload() -> Value {
    json!({
        "tools": [
            {
                "name": "lotkit_status",
                "description": "Deterministically replay an investment ledger and return open tax parcels, adjusted cost bases, cumulative AMIT/RoC adjustments, and DRP residual cash.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "events_path": { "type": "string", "description": "Path to events file (JSONL, CSV, Stake CSV, or portfolio Markdown)." },
                        "fx_path": { "type": "string", "description": "Optional path to FX rates JSON file." },
                        "amma_path": { "type": "string", "description": "Optional path to annual AMMA cost-base adjustments CSV." },
                        "format": { "type": "string", "enum": ["auto", "jsonl", "csv", "portfolio-md", "stake"], "description": "Input file format (default: auto)." },
                        "config_md": { "type": "string", "description": "Path to config Markdown containing ## FX table (for portfolio-md)." },
                        "method": { "type": "string", "enum": ["fifo", "lifo", "hifo", "min-cgt"], "description": "Default parcel disposal method (default: fifo)." },
                        "redact": { "type": "boolean", "description": "Anonymize tickers, platforms, and parcel IDs before returning (default: false)." }
                    },
                    "required": ["events_path"],
                    "additionalProperties": false
                }
            },
            {
                "name": "lotkit_tax_report",
                "description": "Compute deterministic financial-year CGT summaries with ATO loss ordering, 50% CGT discount eligibility, CGT Event E10 gains, and carry-forward losses.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "events_path": { "type": "string", "description": "Path to events file (JSONL, CSV, Stake CSV, or portfolio Markdown)." },
                        "fy": { "type": "string", "description": "Optional financial year filter (e.g. FY2024-25)." },
                        "carry_forward_loss": { "type": ["string", "number"], "description": "Prior-year carry-forward capital loss in base currency (default: 0)." },
                        "fx_path": { "type": "string", "description": "Optional path to FX rates JSON file." },
                        "amma_path": { "type": "string", "description": "Optional path to annual AMMA cost-base adjustments CSV." },
                        "format": { "type": "string", "enum": ["auto", "jsonl", "csv", "portfolio-md", "stake"], "description": "Input file format (default: auto)." },
                        "config_md": { "type": "string", "description": "Path to config Markdown containing ## FX table (for portfolio-md)." },
                        "method": { "type": "string", "enum": ["fifo", "lifo", "hifo", "min-cgt"], "description": "Default parcel disposal method (default: fifo)." },
                        "redact": { "type": "boolean", "description": "Anonymize tickers, platforms, and parcel IDs before returning (default: false)." }
                    },
                    "required": ["events_path"],
                    "additionalProperties": false
                }
            },
            {
                "name": "lotkit_what_if_sell",
                "description": "Simulate selling a symbol on a target date across FIFO, LIFO, HIFO, and MIN_CGT and compute parcel picks and estimated tax savings vs FIFO.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "events_path": { "type": "string", "description": "Path to events file." },
                        "symbol": { "type": "string", "description": "Ticker symbol to simulate selling." },
                        "date": { "type": "string", "description": "Simulated sale date in YYYY-MM-DD format." },
                        "price": { "type": ["string", "number"], "description": "Simulated sale price per unit in base currency." },
                        "units": { "type": ["string", "number"], "description": "Target units to sell (mutually exclusive with raise)." },
                        "raise": { "type": ["string", "number"], "description": "Target net cash proceeds to raise in base currency (mutually exclusive with units)." },
                        "fee": { "type": ["string", "number"], "description": "Brokerage fee in base currency (default: 0)." },
                        "marginal_rate": { "type": ["string", "number"], "description": "Marginal tax rate as a decimal, e.g. 0.37 (default: 0.37)." },
                        "fx_path": { "type": "string", "description": "Optional path to FX rates JSON file." },
                        "amma_path": { "type": "string", "description": "Optional path to annual AMMA cost-base adjustments CSV." },
                        "format": { "type": "string", "enum": ["auto", "jsonl", "csv", "portfolio-md", "stake"], "description": "Input file format (default: auto)." },
                        "config_md": { "type": "string", "description": "Path to config Markdown containing ## FX table (for portfolio-md)." },
                        "redact": { "type": "boolean", "description": "Anonymize tickers and parcel IDs before returning (default: false)." }
                    },
                    "required": ["events_path", "symbol", "date", "price"],
                    "additionalProperties": false
                }
            },
            {
                "name": "lotkit_verify",
                "description": "Verify deterministic ledger replay and return BLAKE3 source file digests, event count, open parcel count, and FY count.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "events_path": { "type": "string", "description": "Path to events file." },
                        "fx_path": { "type": "string", "description": "Optional path to FX rates JSON file." },
                        "amma_path": { "type": "string", "description": "Optional path to annual AMMA cost-base adjustments CSV." },
                        "format": { "type": "string", "enum": ["auto", "jsonl", "csv", "portfolio-md", "stake"], "description": "Input file format (default: auto)." },
                        "config_md": { "type": "string", "description": "Path to config Markdown containing ## FX table (for portfolio-md)." },
                        "method": { "type": "string", "enum": ["fifo", "lifo", "hifo", "min-cgt"], "description": "Default parcel disposal method (default: fifo)." }
                    },
                    "required": ["events_path"],
                    "additionalProperties": false
                }
            }
        ]
    })
}

fn tool_ok(payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [
            {
                "type": "text",
                "text": text
            }
        ],
        "isError": false
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    let err_json = json!({ "error": message.into() });
    let text =
        serde_json::to_string(&err_json).unwrap_or_else(|_| "{\"error\":\"internal\"}".to_string());
    json!({
        "content": [
            {
                "type": "text",
                "text": text
            }
        ],
        "isError": true
    })
}

fn handle_tools_call(params: &Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return tool_err("missing required field 'name' in tools/call params");
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return tool_err("field 'arguments' must be a JSON object");
    }

    let result = match name {
        "lotkit_status" => call_status(&args),
        "lotkit_tax_report" => call_tax_report(&args),
        "lotkit_what_if_sell" => call_what_if_sell(&args),
        "lotkit_verify" => call_verify(&args),
        other => Err(CliError::InvalidInput(format!("unknown tool '{other}'"))),
    };

    match result {
        Ok(payload) => tool_ok(payload),
        Err(err) => tool_err(err.to_string()),
    }
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, CliError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliError::InvalidInput(format!("missing required string argument '{key}'")))
}

fn opt_path(args: &Value, key: &str) -> Result<Option<PathBuf>, CliError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(PathBuf::from(trimmed)))
            }
        }
        Some(_) => Err(CliError::InvalidInput(format!(
            "argument '{key}' must be a string path"
        ))),
    }
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, CliError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed))
            }
        }
        Some(_) => Err(CliError::InvalidInput(format!(
            "argument '{key}' must be a string"
        ))),
    }
}

fn parse_json_decimal(val: &Value, key: &str) -> Result<Decimal, CliError> {
    match val {
        Value::String(s) => Decimal::from_str(s.trim())
            .map_err(|e| CliError::InvalidInput(format!("invalid decimal for '{key}': {e}"))),
        Value::Number(n) => Decimal::from_str(&n.to_string())
            .map_err(|e| CliError::InvalidInput(format!("invalid decimal for '{key}': {e}"))),
        _ => Err(CliError::InvalidInput(format!(
            "argument '{key}' must be a decimal string or number"
        ))),
    }
}

fn req_decimal(args: &Value, key: &str) -> Result<Decimal, CliError> {
    let val = args
        .get(key)
        .ok_or_else(|| CliError::InvalidInput(format!("missing required argument '{key}'")))?;
    parse_json_decimal(val, key)
}

fn opt_decimal(args: &Value, key: &str) -> Result<Option<Decimal>, CliError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(val) => parse_json_decimal(val, key).map(Some),
    }
}

fn parse_replay_params(
    args: &Value,
    carry_forward_loss: Decimal,
) -> Result<ReplayParams, CliError> {
    let events_path = PathBuf::from(req_str(args, "events_path")?);
    let fx_path = opt_path(args, "fx_path")?;
    let amma_path = opt_path(args, "amma_path")?;
    let config_md = opt_path(args, "config_md")?;
    let format = match opt_str(args, "format")? {
        Some(raw) => InputFormat::parse_str(raw)?,
        None => InputFormat::Auto,
    };
    let method: ParcelMethod = match opt_str(args, "method")? {
        Some(raw) => ParcelMethodArg::parse_str(raw)?.into(),
        None => ParcelMethod::Fifo,
    };
    Ok(ReplayParams {
        events_path,
        fx_path,
        amma_path,
        format,
        config_md,
        method,
        carry_forward_loss,
    })
}

fn opt_bool(args: &Value, key: &str) -> Result<bool, CliError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(CliError::InvalidInput(format!(
            "argument '{key}' must be a boolean"
        ))),
    }
}

fn call_status(args: &Value) -> Result<Value, CliError> {
    let params = parse_replay_params(args, Decimal::ZERO)?;
    let redact = opt_bool(args, "redact")?;
    let replayed = load_and_replay(&params)?;
    let state = if redact {
        let mut r = Redactor::new();
        r.redact_state(&replayed.state)
    } else {
        replayed.state
    };
    Ok(serde_json::to_value(&state)?)
}

fn call_tax_report(args: &Value) -> Result<Value, CliError> {
    let carry_forward_loss = opt_decimal(args, "carry_forward_loss")?.unwrap_or(Decimal::ZERO);
    let fy = opt_str(args, "fy")?;
    let redact = opt_bool(args, "redact")?;
    let params = parse_replay_params(args, carry_forward_loss)?;
    let replayed = load_and_replay(&params)?;
    let state = if redact {
        let mut r = Redactor::new();
        r.redact_state(&replayed.state)
    } else {
        replayed.state
    };
    let report = build_tax_report_json(&state, fy);
    Ok(serde_json::to_value(&report)?)
}

fn call_what_if_sell(args: &Value) -> Result<Value, CliError> {
    let params = parse_replay_params(args, Decimal::ZERO)?;
    let redact = opt_bool(args, "redact")?;
    let symbol = req_str(args, "symbol")?.to_string();
    let date_raw = req_str(args, "date")?;
    let sell_date = NaiveDate::parse_from_str(date_raw, "%Y-%m-%d").map_err(|e| {
        CliError::InvalidInput(format!(
            "invalid date '{date_raw}' (expected YYYY-MM-DD): {e}"
        ))
    })?;
    let unit_price_base = req_decimal(args, "price")?;
    let target_units = opt_decimal(args, "units")?;
    let target_net_proceeds_base = opt_decimal(args, "raise")?;
    let fee_base = opt_decimal(args, "fee")?.unwrap_or(Decimal::ZERO);
    let marginal_tax_rate =
        opt_decimal(args, "marginal_rate")?.unwrap_or_else(|| Decimal::new(37, 2));

    let req = WhatIfSellRequest {
        symbol,
        sell_date,
        unit_price_base,
        fee_base,
        target_units,
        target_net_proceeds_base,
        marginal_tax_rate,
    };
    let cmp = execute_what_if(&params, &req)?;
    let cmp = if redact {
        let mut r = Redactor::new();
        r.redact_what_if(&cmp)
    } else {
        cmp
    };
    Ok(serde_json::to_value(&cmp)?)
}

fn call_verify(args: &Value) -> Result<Value, CliError> {
    let params = parse_replay_params(args, Decimal::ZERO)?;
    let replayed = load_and_replay(&params)?;
    let report = build_verify_report(&replayed);
    Ok(serde_json::to_value(&report)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn example_str(rel: &str) -> String {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join(rel)
            .display()
            .to_string()
    }

    fn run_lines(lines: &[Value]) -> Vec<Value> {
        let mut input = String::new();
        for l in lines {
            input.push_str(&serde_json::to_string(l).expect("serialize request"));
            input.push('\n');
        }
        let mut output = Vec::new();
        run_stdio_server(Cursor::new(input.as_bytes()), &mut output).expect("run server");
        let text = String::from_utf8(output).expect("utf8 output");
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("valid json response"))
            .collect()
    }

    #[test]
    fn mcp_lifecycle_and_all_four_tools() {
        let au = example_str("au_etf_amit_5yr.jsonl");
        let stake = example_str("stake_usd_min_cgt.jsonl");
        let fx = example_str("fx_aud.json");
        let ca = example_str("ca_roc_and_merger.jsonl");

        let responses = run_lines(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "lotkit_verify",
                    "arguments": { "events_path": au }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "lotkit_tax_report",
                    "arguments": { "events_path": au, "fy": "FY2023-24" }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "lotkit_what_if_sell",
                    "arguments": {
                        "events_path": stake,
                        "fx_path": fx,
                        "symbol": "NVDA",
                        "date": "2026-04-15",
                        "price": "260.00",
                        "units": 50,
                        "fee": "10.00",
                        "marginal_rate": "0.37"
                    }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "lotkit_status",
                    "arguments": { "events_path": ca }
                }
            }),
        ]);

        assert_eq!(responses.len(), 6);

        assert_eq!(responses[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(responses[0]["result"]["serverInfo"]["name"], "lotkit");
        assert_eq!(responses[0]["result"]["serverInfo"]["version"], "0.1.0");

        let tools = responses[1]["result"]["tools"]
            .as_array()
            .expect("tools array");
        assert_eq!(tools.len(), 4);

        assert_eq!(responses[2]["result"]["isError"], false);
        let verify_text = responses[2]["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        let verify_json: Value = serde_json::from_str(verify_text).expect("verify json");
        assert_eq!(verify_json["status"], "ok");
        assert_eq!(verify_json["fy_count"], 3);

        assert_eq!(responses[3]["result"]["isError"], false);
        let tax_text = responses[3]["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        let tax_json: Value = serde_json::from_str(tax_text).expect("tax json");
        assert_eq!(
            tax_json["fy_summaries"]["FY2023-24"]["e10_amit_gains_base"],
            "70.00"
        );

        assert_eq!(responses[4]["result"]["isError"], false);
        let wif_text = responses[4]["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        let wif_json: Value = serde_json::from_str(wif_text).expect("wif json");
        assert_eq!(wif_json["best_method"], "min_cgt");

        assert_eq!(responses[5]["result"]["isError"], false);
        let status_text = responses[5]["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        let status_json: Value = serde_json::from_str(status_text).expect("status json");
        assert_eq!(status_json["base_currency"], "CAD");
    }

    #[test]
    fn mcp_errors_are_structured_and_never_panic() {
        let mut out = Vec::new();
        let raw = "not-json\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"unknown/method\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"lotkit_verify\",\"arguments\":{\"events_path\":\"/nonexistent/file.jsonl\"}}}\n{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"nonexistent_tool\",\"arguments\":{}}}\n";
        run_stdio_server(Cursor::new(raw.as_bytes()), &mut out).expect("server ok");
        let text = String::from_utf8(out).expect("utf8");
        let resps: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).expect("json"))
            .collect();
        assert_eq!(resps.len(), 4);
        assert_eq!(resps[0]["error"]["code"], -32700);
        assert_eq!(resps[1]["error"]["code"], -32601);
        assert_eq!(resps[2]["result"]["isError"], true);
        assert_eq!(resps[3]["result"]["isError"], true);
    }
}
