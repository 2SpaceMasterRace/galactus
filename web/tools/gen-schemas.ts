// Generate Effect Schema modules from the backend contract in ../schemas/*.schema.json.
//
//   node tools/gen-schemas.ts          write src/schema/generated/*.ts
//   node tools/gen-schemas.ts --check  fail if the committed files differ
//
// Supports the JSON Schema subset the contract uses and fails loudly on
// anything else, so the contract cannot drift into something we decode wrongly.
// `x-galactus-brand: X` decodes to the branded domain type X, checked by `isX`
// in src/domain/ids.ts.

import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";

type Json =
  | null
  | boolean
  | number
  | string
  | ReadonlyArray<Json>
  | { readonly [key: string]: Json };
type JsonObject = { readonly [key: string]: Json };

const schemaDir = fileURLToPath(new URL("../../schemas/", import.meta.url));
const outDir = fileURLToPath(new URL("../src/schema/generated/", import.meta.url));

const supported = new Set([
  "$schema",
  "$id",
  "$ref",
  "$defs",
  "title",
  "description",
  "type",
  "properties",
  "required",
  "additionalProperties",
  "items",
  "enum",
  "const",
  "oneOf",
  "minimum",
  "minLength",
  "x-galactus-brand",
]);

class ContractError extends Error {}

const isObject = (value: Json | undefined): value is JsonObject =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const fail = (path: string, message: string): never => {
  throw new ContractError(`${path}: ${message}`);
};

const field = (node: JsonObject, key: string): Json | undefined =>
  Object.hasOwn(node, key) ? node[key] : undefined;

function literal(value: Json | undefined, path: string): string {
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
    return JSON.stringify(value);
  }
  return fail(path, "only string, number and boolean literals are supported");
}

function refName(ref: Json | undefined, path: string): string {
  if (typeof ref !== "string" || !ref.startsWith("#/$defs/")) {
    return fail(path, "only local #/$defs/<Name> references are supported");
  }
  return ref.slice("#/$defs/".length);
}

/** Translate one schema node into an Effect Schema expression, recording referenced names. */
function expression(
  node: Json | undefined,
  path: string,
  refs: Set<string>,
  brands: Set<string>,
): string {
  if (!isObject(node)) return fail(path, "expected a schema object");
  for (const key of Object.keys(node)) {
    if (!supported.has(key)) fail(path, `unsupported keyword "${key}"`);
  }

  const brand = field(node, "x-galactus-brand");
  if (brand !== undefined) {
    if (typeof brand !== "string" || !/^[A-Z][A-Za-z]*$/.test(brand)) {
      return fail(path, "x-galactus-brand must name a domain type");
    }
    brands.add(brand);
    return `Schema.declare(is${brand}, { identifier: ${JSON.stringify(brand)} })`;
  }

  const ref = field(node, "$ref");
  if (ref !== undefined) {
    const name = refName(ref, path);
    refs.add(name);
    return name;
  }

  const constant = field(node, "const");
  if (constant !== undefined) return `Schema.Literal(${literal(constant, path)})`;

  const choices = field(node, "enum");
  if (choices !== undefined) {
    if (!Array.isArray(choices) || choices.length === 0)
      return fail(path, "enum must be non-empty");
    return `Schema.Literals([${choices.map((c, i) => literal(c, `${path}/enum/${i}`)).join(", ")}])`;
  }

  const oneOf = field(node, "oneOf");
  if (oneOf !== undefined) {
    if (!Array.isArray(oneOf)) return fail(path, "oneOf must be an array");
    const members = oneOf.map((member, i) =>
      expression(member, `${path}/oneOf/${i}`, refs, brands),
    );
    return `Schema.Union([\n  ${members.join(",\n  ")},\n])`;
  }

  const minimum = field(node, "minimum");
  const minLength = field(node, "minLength");
  switch (field(node, "type")) {
    case "string":
      if (minimum !== undefined) fail(path, "minimum does not apply to strings");
      if (minLength === undefined) return "Schema.String";
      if (typeof minLength !== "number") return fail(path, "minLength must be a number");
      return `Schema.String.check(Schema.isMinLength(${minLength}))`;
    case "integer":
    case "number": {
      const base = field(node, "type") === "integer" ? "Schema.Int" : "Schema.Finite";
      if (minLength !== undefined) fail(path, "minLength does not apply to numbers");
      if (minimum === undefined) return base;
      if (typeof minimum !== "number") return fail(path, "minimum must be a number");
      return `${base}.check(Schema.isGreaterThanOrEqualTo(${minimum}))`;
    }
    case "boolean":
      return "Schema.Boolean";
    case "array":
      return `Schema.Array(${expression(field(node, "items"), `${path}/items`, refs, brands)})`;
    case "object": {
      if (field(node, "additionalProperties") !== false) {
        return fail(path, "objects must set additionalProperties: false (no open dictionaries)");
      }
      const properties = field(node, "properties");
      const required = field(node, "required") ?? [];
      if (!isObject(properties) || !Array.isArray(required)) {
        return fail(path, "objects need properties and a required list");
      }
      const lines = Object.entries(properties).map(([key, value]) => {
        const inner = expression(value, `${path}/properties/${key}`, refs, brands);
        const isRequired = required.includes(key);
        return `  ${JSON.stringify(key)}: ${isRequired ? inner : `Schema.optionalKey(${inner})`},`;
      });
      return `Schema.Struct({\n${lines.join("\n")}\n})`;
    }
    default:
      return fail(path, "expected type, const, enum, oneOf or $ref");
  }
}

/** Render one contract file as a TypeScript module. */
export function render(file: string, document: Json): string {
  if (!isObject(document)) return fail(file, "expected a JSON object");
  const title = field(document, "title");
  if (typeof title !== "string") return fail(file, "the root schema needs a title");
  const defs = field(document, "$defs") ?? {};
  if (!isObject(defs)) return fail(file, "$defs must be an object");

  const brands = new Set<string>();
  const definitions = new Map<
    string,
    { code: string; refs: Set<string>; doc: string | undefined }
  >();
  for (const [name, node] of Object.entries(defs)) {
    const refs = new Set<string>();
    const code = expression(node, `${file}#/$defs/${name}`, refs, brands);
    const description = isObject(node) ? field(node, "description") : undefined;
    definitions.set(name, {
      code,
      refs,
      doc: typeof description === "string" ? description : undefined,
    });
  }
  const { $defs: _ignored, ...root } = document;
  const rootRefs = new Set<string>();
  const rootCode = expression(root, `${file}#`, rootRefs, brands);

  // Emit definitions after everything they reference.
  const ordered: Array<string> = [];
  const visiting = new Set<string>();
  const visit = (name: string, from: string) => {
    if (ordered.includes(name)) return;
    if (visiting.has(name)) fail(from, `reference cycle through ${name}`);
    const definition = definitions.get(name);
    if (definition === undefined) return fail(from, `unknown definition ${name}`);
    visiting.add(name);
    for (const ref of definition.refs) visit(ref, `${file}#/$defs/${name}`);
    visiting.delete(name);
    ordered.push(name);
  };
  for (const name of definitions.keys()) visit(name, file);
  for (const name of rootRefs) visit(name, `${file}#`);
  if (definitions.has(title)) fail(file, `title ${title} collides with a definition`);

  const sortedBrands = [...brands].sort();
  const out: Array<string> = [
    `// GENERATED by tools/gen-schemas.ts from schemas/${basename(file)}. Do not edit.`,
    "// Run `pnpm gen:schemas` after changing the contract.",
    "",
    'import { Schema } from "effect";',
  ];
  if (sortedBrands.length > 0) {
    out.push(
      `import { ${sortedBrands.map((b) => `is${b}`).join(", ")} } from "../../domain/ids.ts";`,
    );
  }
  for (const name of [...ordered, title]) {
    const definition = definitions.get(name);
    const code = definition?.code ?? rootCode;
    const doc = definition?.doc ?? (name === title ? field(document, "description") : undefined);
    out.push("");
    if (typeof doc === "string") out.push(`/** ${doc.replaceAll("*/", "* /")} */`);
    out.push(`export const ${name} = ${code};`);
    out.push(`export type ${name} = typeof ${name}.Type;`);
  }
  return `${out.join("\n")}\n`;
}

function main(check: boolean): number {
  const files = readdirSync(schemaDir).filter((name) => name.endsWith(".schema.json"));
  let stale = 0;
  for (const name of files.sort()) {
    const document: Json = JSON.parse(readFileSync(join(schemaDir, name), "utf8"));
    const target = join(outDir, `${name.replace(/\.schema\.json$/, "")}.ts`);
    const code = render(name, document);
    let current: string | undefined;
    try {
      current = readFileSync(target, "utf8");
    } catch {
      current = undefined;
    }
    if (current === code) continue;
    if (check) {
      console.error(`stale: ${target} (run pnpm gen:schemas)`);
      stale += 1;
    } else {
      writeFileSync(target, code);
      console.log(`wrote ${target}`);
    }
  }
  return stale === 0 ? 0 : 1;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  try {
    process.exitCode = main(process.argv.includes("--check"));
  } catch (error) {
    if (!(error instanceof ContractError)) throw error;
    console.error(error.message);
    process.exitCode = 2;
  }
}
