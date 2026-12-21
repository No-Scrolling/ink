// Ink's stand-in for Porffor's driver: the part precompile.js uses.
import parse from './parse.js';
import codegen from './codegen.js';
import './prefs.js';

export default code => {
  globalThis.pageSize = Prefs.pageSize ?? (65536 / 4);

  const t0 = performance.now();
  const program = parse(code);
  const t1 = performance.now();
  const cg = codegen(program);
  cg.times = [ t0, t1, performance.now() ];
  return cg;
};
