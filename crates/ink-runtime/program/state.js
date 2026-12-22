// Moves every variable a program writes into a block which each instance has of its own.
// `INK_STATE` is the address of the running instance's block. A variable keeps its name, type and
// place in the C: it becomes a macro for its offset, which earlier ones add up to.

// The C's top-level chunks: preprocessor lines, comments, functions and declarations.
function* chunks(text) {
  for (let i = 0; i < text.length;) {
    const start = i;
    if (/\s/.test(text[i])) {
      while (/\s/.test(text[i])) i++;
    } else if (text[i] === "#") {
      do i = text.indexOf("\n", i) + 1 || text.length;
      while (i < text.length && text[i - 2] === "\\");
    } else if (text.startsWith("//", i)) {
      i = text.indexOf("\n", i) + 1 || text.length;
    } else if (text.startsWith("/*", i)) {
      i = text.indexOf("*/", i + 2) + 2;
    } else {
      let depth = 0, braceAt = -1, assigned = false;
      for (; i < text.length; i++) {
        const c = text[i];
        if (c === '"' || c === "'") {
          for (i++; text[i] !== c; i++) if (text[i] === "\\") i++;
        } else if (c === "/" && text[i + 1] === "/") {
          i = text.indexOf("\n", i);
        } else if (c === "/" && text[i + 1] === "*") {
          i = text.indexOf("*/", i + 2) + 1;
        } else if (c === "#" && depth === 0 && text[i - 1] === "\n") {
          break;
        } else if (c === "=" && depth === 0) {
          assigned = true;
        } else if (c === "{") {
          if (depth++ === 0 && braceAt < 0) braceAt = i;
        } else if (c === "}") {
          // A function ends here. A type or an initialiser runs on to its semicolon.
          if (--depth === 0 && !assigned && !/^(?:static\s+)?(?:typedef|struct|union|enum)\b/.test(text.slice(start, braceAt))) {
            i++;
            break;
          }
        } else if (c === ";" && depth === 0) {
          i++;
          break;
        }
      }
    }
    yield text.slice(start, i);
  }
}

// Splits at `separator` where it is not inside brackets.
function split(text, separator) {
  const parts = [];
  let depth = 0, from = 0;
  for (let i = 0; i < text.length; i++) {
    if ("([{".includes(text[i])) depth++;
    else if (")]}".includes(text[i])) depth--;
    else if (text[i] === separator && depth === 0) {
      parts.push(text.slice(from, i));
      from = i + 1;
    }
  }
  parts.push(text.slice(from));
  return parts;
}

const zero = value => /^(?:0(?:\.0)?u?(?:ll)?|NULL|\{\s*0(?:\.0)?\s*(?:,\s*0\s*)*\})$/.test(value);

export function instanceState() {
  const fields = new Set(), initialisers = [];
  let end = "0";

  const field = (type, name, dimensions) => {
    const full = `__typeof__(${type}${dimensions})`;
    const at = `INK_AT_${name}`;
    const out = `enum { ${at} = (${end} + _Alignof(${full}) - 1) / _Alignof(${full}) * _Alignof(${full}), INK_END_${name} = ${at} + sizeof(${full}) };\n`
      + `#define ${name} (*(${full}*)(INK_STATE + ${at}))\n`;
    end = `INK_END_${name}`;
    fields.add(name);
    return out;
  };

  const keep = (name, initial) => {
    if (initial && !zero(initial)) initialisers.push(`  ${name} = ${initial};\n`);
  };

  const declaration = chunk => {
    const pointer = chunk.match(/^static\s+([^=(]*)\(\*(\w+)\)(\([^=]*\))\s*(?:=\s*([^;]*))?;$/);
    if (pointer) {
      const [, result, name, parameters, initial] = pointer;
      keep(name, initial);
      return field(`${result}(*)${parameters}`, name, "");
    }
    let out = "", type;
    for (const part of split(chunk.slice("static".length, -1), ",")) {
      const [declarator, ...value] = split(part, "=");
      const match = declarator.trim().match(type === undefined
        ? /^(.*?)([A-Za-z_]\w*)\s*((?:\[[^\]]*\]\s*)*)$/s
        : /^(\**\s*)([A-Za-z_]\w*)\s*((?:\[[^\]]*\]\s*)*)$/s);
      if (!match) throw new Error(`cannot move to an instance: ${chunk}`);
      const [, prefix, name, dimensions] = match;
      // Later declarators share the first one's type, but not its stars.
      const full = type === undefined ? prefix.trim() : `${type}${prefix.trim()}`;
      type ??= prefix.replace(/[\s*]+$/, "").trim();
      if (dimensions.includes("[]")) throw new Error(`a variable of unknown size cannot move to an instance: ${name}`);
      // A tentative declaration may be followed by the definition.
      if (!fields.has(name)) out += field(full, name, dimensions.trim());
      keep(name, value.join("=").trim());
    }
    return out;
  };

  return {
    apply(text) {
      let out = "", conditions = 0;
      for (const chunk of chunks(text)) {
        if (/^#\s*if/.test(chunk)) conditions++;
        else if (/^#\s*endif/.test(chunk)) conditions--;
        const head = chunk.slice(0, chunk.search(/[=({;]|$/));
        const callable = chunk[head.length] === "(";
        if (!/^static\b/.test(chunk) || callable && !/^static\s[^=(]*\(\*/.test(chunk)
          // Each thread has its own `__thread` variable.
          || /^static\s+(?:__thread|inline|typedef|__attribute__)\b/.test(chunk)
          || !chunk.endsWith(";")
          // Constant unless it is a pointer to a constant.
          || /\bconst\b/.test(head) && (!head.includes("*") || /\*\s*const\b/.test(head))) {
          if (callable || chunk.endsWith("}")) {
            const local = chunk.match(/\n\s+static\s+(?!const\b|inline\b)[^\n]*/);
            if (local) throw new Error(`a function's static variable is shared by every instance: ${local[0].trim()}`);
          }
          out += chunk;
          continue;
        }
        // A later variable's offset follows from this one's, which would then not exist.
        if (conditions > 0) throw new Error(`a variable cannot depend on a condition: ${chunk}`);
        out += declaration(chunk);
      }
      return out;
    },
    // Follows the last of the program's C.
    finish() {
      return `\nstatic size_t ink_state_size(void) { return ${end}; }\n`
        + `static void ink_state_initialise(void) {\n${initialisers.join("")}}\n`;
    },
  };
}
