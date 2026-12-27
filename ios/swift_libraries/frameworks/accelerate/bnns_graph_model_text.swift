// Reads the text program and weights of a compiled model folder.
//
// Used by graph contexts made from a path.
// Uses the model file operations to turn each line into a graph step.
//
// Main parts, in order: words, types and literals, operations and functions, stored weights.

import Foundation

// A constant written in the program.
indirect enum ModelLiteral {
  case number(Double)
  case text(String)
  case list([ModelLiteral])
  case blob(path: String, offset: Int)

  var numbers: [Double] {
    switch self {
    case .number(let value): return [value]
    case .list(let parts): return parts.flatMap { $0.numbers }
    case .text, .blob: return []
    }
  }
}

struct ModelType {
  var element: String
  var shape: [Int]
}

struct ModelOperation {
  var results: [(name: String, type: ModelType)]
  var operation: String
  var arguments: [String: [String]]
  var attributes: [String: ModelLiteral]
}

struct ModelFile {
  private let folder: String
  private let words: [String]
  private var next = 0

  init(path: String) throws {
    folder = path
    guard let text = try? String(contentsOfFile: path + "/model.mil", encoding: .utf8) else {
      throw BNNSGraph.Error.unableToCreateGraph
    }
    words = ModelFile.split(text)
  }

  // Cuts the program into names, numbers, quoted texts and single marks.
  private static func split(_ text: String) -> [String] {
    var words: [String] = []
    var word = ""
    var quoted = false
    var escaped = false
    let marks: Set<Character> = ["<", ">", "[", "]", "(", ")", "{", "}", ",", "=", ";", ":"]
    func end() {
      if !word.isEmpty { words.append(word) }
      word = ""
    }
    for character in text {
      if quoted {
        if escaped {
          word.append(character)
          escaped = false
        } else if character == "\\" {
          escaped = true
        } else if character == "\"" {
          words.append(word)
          word = ""
          quoted = false
        } else {
          word.append(character)
        }
      } else if character == "\"" {
        end()
        quoted = true
        word = "\""
      } else if character.isWhitespace {
        end()
      } else if marks.contains(character) && !(character == ">" && word == "-") {
        end()
        words.append(String(character))
      } else {
        word.append(character)
      }
    }
    end()
    return words
  }

  private var peek: String { return next < words.count ? words[next] : "" }

  private mutating func take() -> String {
    let word = peek
    next += 1
    return word
  }

  private mutating func expect(_ word: String) throws {
    guard take() == word else { throw BNNSGraph.Error.unableToMakeGraph("The model program expected \(word).") }
  }

  private mutating func taken(_ word: String) -> Bool {
    if peek != word { return false }
    next += 1
    return true
  }

  // Skips one bracketed block with everything inside it.
  private mutating func skipBlock() {
    var depth = 0
    repeat {
      let word = take()
      if ["<", "[", "(", "{"].contains(word) { depth += 1 }
      if [">", "]", ")", "}"].contains(word) { depth -= 1 }
    } while depth > 0 && next < words.count
  }

  private mutating func type() throws -> ModelType {
    let kind = take()
    guard kind == "tensor" else {
      if peek == "<" { skipBlock() }
      return ModelType(element: kind, shape: [])
    }
    try expect("<")
    let element = take()
    var shape: [Int] = []
    if taken(",") {
      try expect("[")
      while !taken("]") && next < words.count {
        shape.append(Int(take()) ?? -1)
        _ = taken(",")
      }
    }
    try expect(">")
    return ModelType(element: element, shape: shape)
  }

  private static func number(_ word: String) -> Double? {
    if word == "true" { return 1 }
    if word == "false" { return 0 }
    return Double(word)
  }

  private mutating func literal() throws -> ModelLiteral {
    if taken("[") {
      var parts: [ModelLiteral] = []
      while !taken("]") && next < words.count {
        parts.append(try literal())
        _ = taken(",")
      }
      return .list(parts)
    }
    let word = take()
    if word.hasPrefix("\"") { return .text(String(word.dropFirst())) }
    if word == "BLOBFILE" {
      try expect("(")
      var path = ""
      var offset = 0
      while !taken(")") && next < words.count {
        let name = take()
        try expect("=")
        _ = take()
        try expect("(")
        let value = take()
        try expect(")")
        if name == "path" { path = String(value.dropFirst()) }
        if name == "offset" { offset = Int(value) ?? 0 }
        _ = taken(",")
      }
      return .blob(path: path, offset: offset)
    }
    if let value = ModelFile.number(word) { return .number(value) }
    // A typed literal such as a whole number type around its value.
    if taken("(") {
      let inner = try literal()
      try expect(")")
      return inner
    }
    if peek == "<" {
      next -= 1
      _ = try type()
      try expect("(")
      let inner = try literal()
      try expect(")")
      return inner
    }
    return .text(word)
  }

  private mutating func attributes() throws -> [String: ModelLiteral] {
    var found: [String: ModelLiteral] = [:]
    guard taken("[") else { return found }
    while !taken("]") && next < words.count {
      let name = take()
      try expect("=")
      if peek == "tensor" {
        _ = try type()
        try expect("(")
        found[name] = try literal()
        try expect(")")
      } else if peek == "dict" || peek == "list" || peek == "tuple" {
        next += 1
        skipBlock()
        if peek == "(" { skipBlock() }
      } else {
        found[name] = try literal()
      }
      _ = taken(",")
    }
    return found
  }

  private mutating func operation() throws -> ModelOperation {
    var results: [(name: String, type: ModelType)] = []
    repeat {
      let made = try type()
      results.append((take(), made))
    } while taken(",")
    try expect("=")
    let operation = take()
    try expect("(")
    var arguments: [String: [String]] = [:]
    while !taken(")") && next < words.count {
      let name = take()
      try expect("=")
      if peek == "(" || peek == "[" {
        next += 1
        var names: [String] = []
        while peek != ")" && peek != "]" && next < words.count {
          names.append(take())
          _ = taken(",")
        }
        next += 1
        arguments[name] = names
      } else {
        arguments[name] = [take()]
      }
      _ = taken(",")
    }
    let found = try attributes()
    _ = taken(";")
    return ModelOperation(results: results, operation: operation, arguments: arguments, attributes: found)
  }

  private mutating func function() throws -> CompiledGraph {
    let name = take()
    if peek == "<" { skipBlock() }
    try expect("(")
    var builder = ModelSteps(file: self)
    while !taken(")") && next < words.count {
      let made = try type()
      builder.argument(take(), made)
      _ = taken(",")
    }
    if peek == "[" { skipBlock() }
    try expect("{")
    while !taken("}") && next < words.count {
      try builder.add(try operation())
    }
    try expect("->")
    try expect("(")
    var outputs: [String] = []
    while !taken(")") && next < words.count {
      outputs.append(take())
      _ = taken(",")
    }
    _ = taken(";")
    return try builder.graph(name: name, outputs: outputs)
  }

  func graphs() throws -> [CompiledGraph] {
    var reader = self
    var found: [CompiledGraph] = []
    while reader.next < reader.words.count {
      if reader.take() == "func" { found.append(try reader.function()) }
    }
    return found
  }

  // The values of a constant kept in the weight file, after a header naming where they start.
  func stored(_ path: String, offset: Int, type: ModelType) throws -> [Double] {
    let real = path.replacingOccurrences(of: "@model_path", with: folder)
    guard let data = FileManager.default.contents(atPath: real), offset >= 0, offset + 24 <= data.count else {
      throw BNNSGraph.Error.unableToCreateGraph
    }
    return try data.withUnsafeBytes { bytes -> [Double] in
      func word(_ at: Int) -> Int {
        return Int(truncatingIfNeeded: bytes.loadUnaligned(fromByteOffset: offset + at, as: UInt64.self))
      }
      let size = word(8)
      let start = word(16)
      guard size >= 0, start >= 0, start + size <= bytes.count else { throw BNNSGraph.Error.unableToCreateGraph }
      let element = modelDataType(type.element)
      let count = size / max(byteCount(of: element), 1)
      let base = bytes.baseAddress! + start
      return (0 ..< count).map { loadValue(base, at: $0, type: element) }
    }
  }
}

func modelDataType(_ element: String) -> BNNSDataType {
  switch element {
  case "fp16": return .float16
  case "int8": return .int8
  case "uint8": return .uint8
  case "int16": return .int16
  case "uint16": return .uint16
  case "int32": return .int32
  case "uint32": return .uint32
  case "int64": return dataType(0x20040)
  case "bool": return dataType(0x100008)
  default: return .float
  }
}
