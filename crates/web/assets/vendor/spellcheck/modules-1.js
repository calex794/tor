// Pinned third-party nspell modules; see nspell.LICENSE.
// Upstream lib/index.js, git blob ea05353ce6414e9fe25ec523745839160b9586f7
torSpellModules["lib/index.js"] = function (module, exports, require) {
'use strict'

var buffer = require('is-buffer')
var affix = require('./util/affix.js')

module.exports = NSpell

var proto = NSpell.prototype

proto.correct = require('./correct.js')
proto.suggest = require('./suggest.js')
proto.spell = require('./spell.js')
proto.add = require('./add.js')
proto.remove = require('./remove.js')
proto.wordCharacters = require('./word-characters.js')
proto.dictionary = require('./dictionary.js')
proto.personal = require('./personal.js')

// Construct a new spelling context.
function NSpell(aff, dic) {
  var index = -1
  var dictionaries

  if (!(this instanceof NSpell)) {
    return new NSpell(aff, dic)
  }

  if (typeof aff === 'string' || buffer(aff)) {
    if (typeof dic === 'string' || buffer(dic)) {
      dictionaries = [{dic: dic}]
    }
  } else if (aff) {
    if ('length' in aff) {
      dictionaries = aff
      aff = aff[0] && aff[0].aff
    } else {
      if (aff.dic) {
        dictionaries = [aff]
      }

      aff = aff.aff
    }
  }

  if (!aff) {
    throw new Error('Missing `aff` in dictionary')
  }

  aff = affix(aff)

  this.data = Object.create(null)
  this.compoundRuleCodes = aff.compoundRuleCodes
  this.replacementTable = aff.replacementTable
  this.conversion = aff.conversion
  this.compoundRules = aff.compoundRules
  this.rules = aff.rules
  this.flags = aff.flags

  if (dictionaries) {
    while (++index < dictionaries.length) {
      if (dictionaries[index].dic) {
        this.dictionary(dictionaries[index].dic)
      }
    }
  }
}
};
// Upstream lib/correct.js, git blob 7f4b439ad3ae65e49cb67e60ce1db37c7980bc29
torSpellModules["lib/correct.js"] = function (module, exports, require) {
'use strict'

var form = require('./util/form.js')

module.exports = correct

// Check spelling of `value`.
function correct(value) {
  return Boolean(form(this, value))
}
};
// Upstream lib/dictionary.js, git blob 8190a94b2493fec1cb82c6fba6fd0653c7c6818c
torSpellModules["lib/dictionary.js"] = function (module, exports, require) {
'use strict'

var parse = require('./util/dictionary.js')

module.exports = add

// Add a dictionary file.
function add(buf) {
  var self = this
  var index = -1
  var rule
  var source
  var character
  var offset

  parse(buf, self, self.data)

  // Regenerate compound expressions.
  while (++index < self.compoundRules.length) {
    rule = self.compoundRules[index]
    source = ''
    offset = -1

    while (++offset < rule.length) {
      character = rule.charAt(offset)
      source += self.compoundRuleCodes[character].length
        ? '(?:' + self.compoundRuleCodes[character].join('|') + ')'
        : character
    }

    self.compoundRules[index] = new RegExp(source, 'i')
  }

  return self
}
};
// Upstream lib/spell.js, git blob 68455c4bb080a7ce21f7740f3faa54da801aec70
torSpellModules["lib/spell.js"] = function (module, exports, require) {
'use strict'

var form = require('./util/form.js')
var flag = require('./util/flag.js')

module.exports = spell

// Check spelling of `word`.
function spell(word) {
  var self = this
  var value = form(self, word, true)

  // Hunspell also provides `root` (root word of the input word), and `compound`
  // (whether `word` was compound).
  return {
    correct: self.correct(word),
    forbidden: Boolean(
      value && flag(self.flags, 'FORBIDDENWORD', self.data[value])
    ),
    warn: Boolean(value && flag(self.flags, 'WARN', self.data[value]))
  }
}
};
// Upstream lib/add.js, git blob bec47abd9b43111b16c5f7a749259686cbe681e3
torSpellModules["lib/add.js"] = function (module, exports, require) {
'use strict'

var push = require('./util/add.js')

module.exports = add

var NO_CODES = []

// Add `value` to the checker.
function add(value, model) {
  var self = this

  push(self.data, value, self.data[model] || NO_CODES, self)

  return self
}
};
// Upstream lib/remove.js, git blob 34537b8fdfbf1d264ee8bb8d5d1c78131e1166da
torSpellModules["lib/remove.js"] = function (module, exports, require) {
'use strict'

module.exports = remove

// Remove `value` from the checker.
function remove(value) {
  var self = this

  delete self.data[value]

  return self
}
};
// Upstream lib/word-characters.js, git blob 7cb7b296b9ad1286f1d6ce51abf41fb8479aa1dd
torSpellModules["lib/word-characters.js"] = function (module, exports, require) {
'use strict'

module.exports = wordCharacters

// Get the word characters defined in affix.
function wordCharacters() {
  return this.flags.WORDCHARS || null
}
};
// Upstream lib/personal.js, git blob 5514e8816cefd9d60af2e415dade240b11b69ba6
torSpellModules["lib/personal.js"] = function (module, exports, require) {
'use strict'

module.exports = add

// Add a dictionary.
function add(buf) {
  var self = this
  var lines = buf.toString('utf8').split('\n')
  var index = -1
  var line
  var forbidden
  var word
  var flag

  // Ensure there’s a key for `FORBIDDENWORD`: `false` cannot be set through an
  // affix file so its safe to use as a magic constant.
  if (self.flags.FORBIDDENWORD === undefined) self.flags.FORBIDDENWORD = false
  flag = self.flags.FORBIDDENWORD

  while (++index < lines.length) {
    line = lines[index].trim()

    if (!line) {
      continue
    }

    line = line.split('/')
    word = line[0]
    forbidden = word.charAt(0) === '*'

    if (forbidden) {
      word = word.slice(1)
    }

    self.add(word, line[1])

    if (forbidden) {
      self.data[word].push(flag)
    }
  }

  return self
}
};
