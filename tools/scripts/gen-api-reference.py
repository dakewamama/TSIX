import argparse
import json
import re
import shlex
from pathlib import Path
from urllib.parse import quote, urlencode, urlsplit

from ruamel.yaml import YAML

ROOT = Path(__file__).resolve().parents[2]
CONTRACTS = ROOT / "contracts/openapi"
OUTPUT = ROOT / "docs/api-reference.md"
METHODS = {"get", "put", "post", "delete", "options", "head", "patch", "trace"}


def resolve(spec, node):
    if "$ref" in node:
        reference = node["$ref"]
        if not reference.startswith("#/"):
            raise ValueError(f"Unsupported reference {reference}")
        node = spec
        for part in reference[2:].split("/"):
            node = node[part.replace("~1", "/").replace("~0", "~")]
    return node


def local_server(servers):
    for server in servers:
        url = urlsplit(server["url"])
        if (
            url.scheme in {"http", "https"}
            and url.hostname in {"localhost", "127.0.0.1", "::1"}
            and url.username is None
            and not url.query
            and not url.fragment
        ):
            return server["url"].rstrip("/")
    raise ValueError("No loopback HTTP server in the contract")


def curl_request(spec, path, item, method, operation, example):
    unknown = example.keys() - {"path", "query", "headers", "bearer", "json"}
    if unknown:
        raise ValueError(f"Unknown example fields {sorted(unknown)}")

    parameters = {}
    for entry in item.get("parameters", []) + operation.get("parameters", []):
        param = resolve(spec, entry)
        parameters[param["in"], param["name"]] = param

    supported = {"path": "path", "query": "query", "header": "headers"}
    if locations := {location for location, _ in parameters} - supported.keys():
        raise ValueError(f"Unsupported parameter locations {sorted(locations)}")
    for location, field in supported.items():
        values = example.get(field, {})
        declared = {name for kind, name in parameters if kind == location}
        required = {
            name for name in declared if parameters[location, name].get("required")
        }
        if missing := required - values.keys():
            raise ValueError(f"Missing example {field} values {sorted(missing)}")
        if extra := values.keys() - declared:
            raise ValueError(f"Unknown example {field} values {sorted(extra)}")

    path_values = example.get("path", {})
    if set(re.findall(r"\{([^{}]+)\}", path)) != path_values.keys():
        raise ValueError(f"Example path values do not match {path}")
    url = local_server(
        operation.get("servers", item.get("servers", spec.get("servers", [])))
    )
    url += re.sub(
        r"\{([^{}]+)\}", lambda match: quote(path_values[match[1]], safe=""), path
    )
    if example.get("query"):
        url += "?" + urlencode(example["query"])

    required_headers = [
        name
        for (location, name), param in parameters.items()
        if location == "header" and param.get("required")
    ]
    authentication = []
    headers = dict(example.get("headers", {}))
    requirements = operation.get("security", spec.get("security", []))
    secured = [option for option in requirements if option]
    if secured:
        if len(secured) != 1 or len(secured[0]) != 1:
            raise ValueError("Unsupported combination of security schemes")
        name, scopes = next(iter(secured[0].items()))
        scheme = resolve(spec, spec["components"]["securitySchemes"][name])
        if (scheme["type"], scheme.get("scheme", "").lower(), scopes) != (
            "http",
            "bearer",
            [],
        ):
            raise ValueError(f"Unsupported security scheme {name}")
        if not example.get("bearer"):
            raise ValueError(f"Missing example bearer token for {name}")
        label = (
            "Optional bearer token" if {} in requirements else "Bearer token required"
        )
        authentication.append(f"{label} (`{name}`, via `Authorization`).")
        if description := scheme.get("description"):
            authentication.append(description)
        headers["Authorization"] = f"Bearer {example['bearer']}"
    elif "bearer" in example:
        raise ValueError("Unexpected example bearer token")
    elif not required_headers:
        authentication.append("Authentication is not required.")

    body = resolve(spec, operation.get("requestBody", {}))
    has_json = "json" in example
    if body.get("required") and not has_json:
        raise ValueError("Missing example request body")
    if has_json:
        content = body.get("content", {})
        if "application/json" not in content:
            raise ValueError("The operation does not accept a JSON request body")
        schema = resolve(spec, content["application/json"]["schema"])
        data = example["json"]
        if schema.get("type") != "object" or not isinstance(data, dict):
            raise ValueError("Expected an object as the example request body")
        if missing := set(schema.get("required", [])) - data.keys():
            raise ValueError(f"Missing example body properties {sorted(missing)}")
        if schema.get("additionalProperties") is False:
            if extra := data.keys() - schema.get("properties", {}).keys():
                raise ValueError(f"Unknown example body properties {sorted(extra)}")
        headers["Content-Type"] = "application/json"

    command = [f"curl --request {method.upper()} {shlex.quote(url)}"]
    command.extend(
        f"  --header {shlex.quote(f'{name}: {value}')}"
        for name, value in headers.items()
    )
    if has_json:
        command.append(f"  --data {shlex.quote(json.dumps(example['json'], indent=2))}")
    return " \\\n".join(command), authentication, required_headers


def render_reference():
    examples = json.loads(
        (CONTRACTS / "request-examples.json").read_text(encoding="utf-8")
    )
    sources = sorted(CONTRACTS.glob("*.yaml"))
    if examples.keys() != {source.name for source in sources}:
        raise ValueError(
            "Request examples must cover exactly the checked-in OpenAPI files"
        )
    yaml = YAML(typ="safe")
    sections = [
        "# Public API reference",
        "<!-- Generated by `mise run gen:api-reference`. -->",
        "The requests use local Compose URLs and illustrative values. Replace the placeholders "
        "with values from your local setup. Use a fresh expiration time, timestamp, and nonce "
        "where the request requires them.",
        "For agent-signature headers, see the [TypeScript SDK](../sdks/ts/README.md) "
        "or [Python SDK](../sdks/python/README.md).",
    ]
    for source in sources:
        spec = yaml.load(source.read_text(encoding="utf-8"))
        service_examples = examples[source.name]
        seen = set()
        sections.extend(
            [
                f"## {spec['info']['title']}",
                spec["info"]["description"],
                f"[OpenAPI contract](../contracts/openapi/{source.name})",
            ]
        )
        for path, entry in spec["paths"].items():
            item = resolve(spec, entry)
            operations = [
                (method, operation)
                for method, operation in item.items()
                if method in METHODS
            ]
            if not operations:
                continue
            sections.append(f"### `{path}`")
            for method, operation in operations:
                operation_id = operation.get("operationId")
                endpoint = f"{source.name} {method.upper()} {path}"
                if not operation_id or operation_id in seen:
                    raise ValueError(f"{endpoint} needs a unique operationId")
                if operation_id not in service_examples:
                    raise ValueError(
                        f"{endpoint} is missing a request example for {operation_id}"
                    )
                seen.add(operation_id)
                try:
                    command, authentication, headers = curl_request(
                        spec,
                        path,
                        item,
                        method,
                        operation,
                        service_examples[operation_id],
                    )
                except (KeyError, TypeError, ValueError) as error:
                    raise ValueError(f"{endpoint} ({operation_id}): {error}") from error
                sections.append(f"#### `{method.upper()} {path}`")
                sections.extend(
                    operation[field]
                    for field in ("summary", "description")
                    if field in operation
                )
                if authentication:
                    sections.append(" ".join(authentication))
                if headers:
                    sections.append("**Required request headers**")
                    sections.append("\n".join(f"- `{name}`" for name in headers))
                sections.append(f"```sh\n{command}\n```")
                responses = [
                    f"- `{status}` {resolve(spec, response)['description']}"
                    for status, response in operation["responses"].items()
                ]
                sections.extend(["**Responses**", "\n".join(responses)])
        if stale := service_examples.keys() - seen:
            raise ValueError(
                f"{source.name} has request examples for unknown operations {sorted(stale)}"
            )
    return "\n\n".join(sections) + "\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--check", action="store_true", help="Check the reference without writing it"
    )
    args = parser.parse_args()
    try:
        expected = render_reference()
    except ValueError as error:
        parser.exit(1, f"API reference generation failed: {error}\n")
    if args.check:
        if not OUTPUT.is_file() or OUTPUT.read_text(encoding="utf-8") != expected:
            parser.exit(
                1, "API reference is out of date. Run `mise run gen:api-reference`.\n"
            )
        print("API reference is up to date.")
    else:
        OUTPUT.write_text(expected, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
