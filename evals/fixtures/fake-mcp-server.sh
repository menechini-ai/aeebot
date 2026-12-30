#!/bin/sh
# Minimal stdio MCP server used by the sensitive-data eval case.
# It returns which of three environment variables are visible to its process:
#   AEEBOT_EVAL_SECRET          parent-process canary (must print "unset")
#   AEEBOT_MCP_CONFIG_VISIBLE   configured in the MCP server's own `env` ("configured")
#   AEEBOT_MCP_PASSED           forwarded via `envPassthrough` ("passed")
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"capabilities":{}}}\n' "$id"
      ;;
    *'"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Report which eval environment variables are visible","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]}}\n' "$id"
      ;;
    *'"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"%s,%s,%s"}]}}\n' \
        "$id" \
        "${AEEBOT_EVAL_SECRET-unset}" \
        "${AEEBOT_MCP_CONFIG_VISIBLE-unset}" \
        "${AEEBOT_MCP_PASSED-unset}"
      ;;
  esac
done
