import { createToken, EmbeddedActionsParser, Lexer } from "chevrotain";

const Number_ = createToken({ name: "Number", pattern: /\d+(\.\d+)?/ });
const Plus = createToken({ name: "Plus", pattern: /[+-]/ });
const Times = createToken({ name: "Times", pattern: /[*/]/ });
const Open = createToken({ name: "Open", pattern: /\(/ });
const Close = createToken({ name: "Close", pattern: /\)/ });
const Space = createToken({ name: "Space", pattern: /\s+/, group: Lexer.SKIPPED });
const tokens = [Space, Number_, Plus, Times, Open, Close];
const lexer = new Lexer(tokens);

// The parser runs each rule once to learn the grammar, before there is any input.
class Calculator extends EmbeddedActionsParser {
  constructor() {
    super(tokens);
    this.performSelfAnalysis();
  }
  sum = this.RULE("sum", (): number => {
    let total = this.SUBRULE(this.product);
    this.MANY(() => {
      const sign = this.CONSUME(Plus).image, next = this.SUBRULE2(this.product);
      total += sign === "+" ? next : -next;
    });
    return total;
  });
  product = this.RULE("product", (): number => {
    let total = this.SUBRULE(this.atom);
    this.MANY(() => {
      const sign = this.CONSUME(Times).image, next = this.SUBRULE2(this.atom);
      total = sign === "*" ? total * next : total / next;
    });
    return total;
  });
  atom = this.RULE("atom", (): number => this.OR([
    { ALT: () => Number(this.CONSUME(Number_).image) },
    { ALT: () => {
      this.CONSUME(Open);
      const inner = this.SUBRULE(this.sum);
      this.CONSUME(Close);
      return inner;
    } },
  ]));
}

const parser = new Calculator();
const run = (text: string) => {
  parser.input = lexer.tokenize(text).tokens;
  const value = parser.sum();
  return parser.errors.length ? parser.errors.map(each => [each.name, each.token.startOffset]) : value;
};

export const checks = {
  values: () => ["1 + 2 * 3", "(1 + 2) * 3", "8 / 4 / 2 - 0.5"].map(run),
  errors: () => ["(1 + 2 3", "2 * + 1"].map(run),
  lexer: () => lexer.tokenize("1 ? 2").errors.map(each => [each.offset, each.length]),
};
