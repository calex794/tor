'use strict';

// S023 custom chapter expressions. Compile a restricted regular language
// to an ordered Thompson VM. No user expression is sent to JS RegExp as a
// complete pattern. At most one thread per instruction per input position,
// no backtracking, no lookaround/backreferences, bounded program and scan.
const IMPORT_REGEX_MAX = 256;
const IMPORT_REGEX_STATES = 256;
const IMPORT_REGEX_STEPS = 100_000_000;
const IMPORT_REGEX_ERROR = 'Некорректное регулярное выражение: ';

class ImportRegexParser {
  constructor(source, insensitive) {
    if (typeof source !== 'string' || !source.length || source.length > IMPORT_REGEX_MAX) {
      throw new Error(IMPORT_REGEX_ERROR + 'от 1 до 256 символов.');
    }
    if (/[\u0000-\u001f\u007f]/u.test(source)) throw new Error(IMPORT_REGEX_ERROR + 'управляющие символы.');
    if (source.startsWith('(?i)')) {
      insensitive = true;
      source = source.slice(4);
    }
    if (source.startsWith('^')) source = source.slice(1);
    // Strip only an unescaped final anchor; escaped dollars are literals.
    let slashes = 0;
    for (let i = source.length - 2; i >= 0 && source[i] === '\\'; i--) slashes++;
    if (source.endsWith('$') && slashes % 2 === 0) source = source.slice(0, -1);
    this.tokens = Array.from(source);
    this.pos = 0;
    this.groups = 0;
    this.flags = insensitive ? 'iu' : 'u';
  }

  error(message) { throw new Error(IMPORT_REGEX_ERROR + message + ' (позиция ' + (this.pos + 1) + ').'); }
  peek() { return this.tokens[this.pos]; }
  take() { return this.tokens[this.pos++]; }

  parse() {
    const node = this.alternative();
    if (this.pos !== this.tokens.length) this.error('лишний символ');
    return node;
  }

  alternative() {
    const options = [this.sequence()];
    while (this.peek() === '|') {
      this.take();
      options.push(this.sequence());
    }
    return options.length === 1 ? options[0] : { kind:'alt', options };
  }

  sequence() {
    const nodes = [];
    while (this.peek() !== undefined && this.peek() !== ')' && this.peek() !== '|') {
      nodes.push(this.repetition());
    }
    return { kind:'seq', nodes };
  }

  repetition() {
    const atom = this.atom();
    let min, max;
    switch (this.peek()) {
      case '*': this.take(); min = 0; max = Infinity; break;
      case '+': this.take(); min = 1; max = Infinity; break;
      case '?': this.take(); min = 0; max = 1; break;
      case '{': {
        this.take();
        min = this.integer();
        max = min;
        if (this.peek() === ',') {
          this.take();
          max = this.peek() === '}' ? Infinity : this.integer();
        }
        if (this.take() !== '}' || max < min) this.error('неверный диапазон повторений');
        break;
      }
      default: return atom;
    }
    const lazy = this.peek() === '?';
    if (lazy) this.take();
    if (['*','+','?','{'].includes(this.peek())) this.error('лишний квантификатор');
    return { kind:'repeat', atom, min, max, lazy };
  }

  integer() {
    let digits = '';
    while (this.peek() !== undefined && /^[0-9]$/.test(this.peek())) digits += this.take();
    const number = Number(digits);
    if (!digits || number > 64) this.error('граница повторения должна быть от 0 до 64');
    return number;
  }

  escape() {
    const char = this.take();
    if (char === undefined) this.error('незавершённое экранирование');
    if ('dDsSwWtnr'.includes(char)) return '\\' + char;
    if ('\\.^$*+?()[]{}|-'.includes(char)) {
      // A fixed-width escaped code point, safe both inside and outside [].
      return '\\u{' + char.codePointAt(0).toString(16) + '}';
    }
    this.error('неподдерживаемая escape-последовательность или обратная ссылка');
  }

  charClass() {
    let source = '[';
    if (this.peek() === '^') source += this.take();
    let count = 0;
    while (this.peek() !== undefined && this.peek() !== ']') {
      const char = this.take();
      if (char === '[') this.error('вложенный класс символов');
      source += char === '\\' ? this.escape() : char;
      count++;
    }
    if (this.take() !== ']' || !count) this.error('пустой или незакрытый класс символов');
    // Only one atom is passed to the native engine, never repetition,
    // groups or alternation; the parser owns the closing bracket.
    return this.predicate(source + ']');
  }

  predicate(atom) {
    let re;
    try { re = new RegExp('^(?:' + atom + ')$', this.flags); }
    catch (_) { this.error('неверный класс символов'); }
    return { kind:'char', test:char => re.test(char) };
  }

  atom() {
    const char = this.take();
    if (char === undefined) this.error('ожидается символ');
    if (char === '(') {
      let capture = true;
      if (this.peek() === '?') {
        this.take();
        if (this.take() !== ':') this.error('поддерживаются только группы (...) и (?:...)');
        capture = false;
      }
      const group = capture ? ++this.groups : 0;
      const body = this.alternative();
      if (this.take() !== ')') this.error('незакрытая группа');
      return group === 1 ? { kind:'capture', body } : body;
    }
    if (char === '[') return this.charClass();
    if (char === '\\') return this.predicate(this.escape());
    if (char === '.') return { kind:'char', test:c => c !== '\n' && c !== '\r' && c !== '\u2028' && c !== '\u2029' };
    if ('^$*+?{}]'.includes(char)) this.error('неожиданный служебный символ');
    return this.predicate('\\u{' + char.codePointAt(0).toString(16) + '}');
  }
}

class ImportRegexProgram {
  constructor(ast) {
    this.code = [];
    this.compileSteps = 0;
    const end = this.emit({ kind:'match' });
    this.start = this.compile(ast, end);
  }

  emit(instruction) {
    if (this.code.length >= IMPORT_REGEX_STATES) {
      throw new Error(IMPORT_REGEX_ERROR + 'слишком сложный шаблон (более 256 состояний).');
    }
    this.code.push(instruction);
    return this.code.length - 1;
  }

  branch(first, second, lazy) {
    return { kind:'split', first:lazy ? second : first, second:lazy ? first : second };
  }

  compile(node, next) {
    // Even repetitions of empty groups consume compilation work. Bound
    // AST expansion separately from emitted states to avoid exponential
    // compile time when a nested repetition emits no instructions.
    if (++this.compileSteps > 4096) {
      throw new Error(IMPORT_REGEX_ERROR + 'слишком сложное вложение повторений.');
    }
    switch (node.kind) {
      case 'seq':
        for (let i = node.nodes.length - 1; i >= 0; i--) next = this.compile(node.nodes[i], next);
        return next;
      case 'char': return this.emit({ kind:'char', test:node.test, next });
      case 'alt': {
        const starts = node.options.map(option => this.compile(option, next));
        let result = starts.pop();
        while (starts.length) result = this.emit(this.branch(starts.pop(), result, false));
        return result;
      }
      case 'capture': {
        const end = this.emit({ kind:'saveEnd', next });
        return this.emit({ kind:'saveStart', next:this.compile(node.body, end) });
      }
      case 'repeat': {
        if (node.max === Infinity) {
          const loop = this.emit({ kind:'split' });
          const body = this.compile(node.atom, loop);
          this.code[loop] = this.branch(body, next, node.lazy);
          next = loop;
        } else {
          // Each optional copy must exit to the original continuation,
          // not to another optional copy after it chose to skip.
          const exit = next;
          for (let i = node.min; i < node.max; i++) {
            next = this.emit(this.branch(this.compile(node.atom, next), exit, node.lazy));
          }
        }
        for (let i = 0; i < node.min; i++) next = this.compile(node.atom, next);
        return next;
      }
      default: throw new Error('Внутренняя ошибка выражения.');
    }
  }
}

class ImportRegexMatcher {
  constructor(pattern, options = {}) {
    const parser = new ImportRegexParser(pattern, options.ignoreCase === true);
    this.program = new ImportRegexProgram(parser.parse());
    this.sequence = options.sequence === true;
    if (!parser.groups && !this.sequence) {
      throw new Error(IMPORT_REGEX_ERROR + 'добавьте группу с номером (\\d+) или выберите нумерацию по порядку.');
    }
    this.nextNumber = 1;
    this.steps = 0;
    this.budget = options.budget ?? IMPORT_REGEX_STEPS;
    if (!Number.isSafeInteger(this.budget) || this.budget < 1 || this.budget > IMPORT_REGEX_STEPS) {
      throw new Error(IMPORT_REGEX_ERROR + 'неверный бюджет вычислений.');
    }
    this.seen = new Uint32Array(this.program.code.length);
    this.generation = 0;
  }

  // Ordered epsilon closure. Deduplication by instruction is sound because
  // capture values never influence matching (backreferences are forbidden).
  // Higher-priority greedy/lazy branches win equal-position ambiguities.
  closure(seeds, position) {
    const result = [];
    const stack = seeds.slice().reverse();
    const code = this.program.code;
    const generation = ++this.generation;
    while (stack.length) {
      const thread = stack.pop();
      if (++this.steps > this.budget) {
        throw new Error('Шаблон слишком затратен для этого файла. Упростите регулярное выражение.');
      }
      if (this.seen[thread.pc] === generation) continue;
      this.seen[thread.pc] = generation;
      const op = code[thread.pc];
      if (op.kind === 'split') {
        stack.push({ ...thread, pc:op.second }, { ...thread, pc:op.first });
      } else if (op.kind === 'saveStart') {
        stack.push({ pc:op.next, start:position, end:-1 });
      } else if (op.kind === 'saveEnd') {
        stack.push({ ...thread, pc:op.next, end:position });
      } else result.push(thread);
    }
    return result;
  }

  match(text) {
    // All expressions match a complete trimmed line, never a substring.
    // The scanner already bounds the input to 4096 raw heading bytes.
    text = text.trim();
    if (!text || text.length > 4096) return null;
    let threads = this.closure([{ pc:this.program.start, start:-1, end:-1 }], 0);
    let offset = 0;
    for (const char of text) {
      const next = [];
      for (const thread of threads) {
        const op = this.program.code[thread.pc];
        if (op.kind === 'char' && op.test(char)) next.push({ ...thread, pc:op.next });
      }
      if (!next.length) return null;
      offset += char.length;
      threads = this.closure(next, offset);
    }
    const match = threads.find(thread => this.program.code[thread.pc].kind === 'match');
    if (!match) return null;
    const captured = match.start >= 0 && match.end >= match.start
      ? text.slice(match.start, match.end) : '';
    const number = this.sequence ? this.nextNumber++ : (/^[0-9]+$/.test(captured) ? Number(captured) : 0);
    return Number.isSafeInteger(number) && number >= 1 && number <= 1_000_000 ? number : 0;
  }
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = { ImportRegexMatcher, IMPORT_REGEX_STEPS };
}
