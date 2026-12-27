// Values flowing through a graph, row major, and the shape arithmetic on them.
//
// Used by the graph operations.
// Uses the index math, which counts with the first index fastest, on reversed shapes.
//
// Main parts, in order: the value, coordinates, broadcasting, picking by map, reducing, matrices.

struct GraphValue {
  var shape: [Int]
  var values: [Double]

  var count: Int { return shape.reduce(1, *) }

  init(_ shape: [Int], _ values: [Double]) {
    self.shape = shape
    self.values = values
  }

  init(scalar: Double) {
    self.init([], [scalar])
  }

  init(zeros shape: [Int]) {
    self.init(shape, [Double](repeating: 0, count: shape.reduce(1, *)))
  }

  init(shape: [Int], _ value: (_ place: [Int]) -> Double) {
    let count = shape.reduce(1, *)
    self.init(shape, (0 ..< count).map { value(rowPlace($0, shape)) })
  }

  func axis(_ axis: Int) -> Int {
    return axis < 0 ? axis + shape.count : axis
  }

  subscript(place: [Int]) -> Double {
    return values[rowOffset(place, shape)]
  }
}

func rowPlace(_ index: Int, _ shape: [Int]) -> [Int] {
  return coordinates(of: index, in: shape.reversed()).reversed()
}

func rowOffset(_ place: [Int], _ shape: [Int]) -> Int {
  return offset(of: place.reversed(), in: shape.reversed())
}

// The shape two arrays stretch to when their dimensions are matched from the last one.
func commonShape(_ shapes: [[Int]]) -> [Int] {
  let rank = shapes.map { $0.count }.max() ?? 0
  return (0 ..< rank).map { axis in
    var length = 1
    for shape in shapes where axis >= rank - shape.count {
      let own = shape[axis - (rank - shape.count)]
      if own != 1 { length = own }
    }
    return length
  }
}

func spread(_ value: GraphValue, to shape: [Int]) -> [Double] {
  if value.shape == shape { return value.values }
  let padded = [Int](repeating: 1, count: max(shape.count - value.shape.count, 0)) + value.shape
  return broadcastMap(from: padded.reversed(), to: shape.reversed()).map { value.values[$0] }
}

// Applies a function position by position to stretched arrays.
func combine(_ inputs: [GraphValue], _ function: ([Double]) -> Double) -> GraphValue {
  let shape = commonShape(inputs.map { $0.shape })
  let wide = inputs.map { spread($0, to: shape) }
  let count = shape.reduce(1, *)
  var given = [Double](repeating: 0, count: inputs.count)
  let values = (0 ..< count).map { index -> Double in
    for number in wide.indices { given[number] = wide[number][index] }
    return function(given)
  }
  return GraphValue(shape, values)
}

// Each result position takes the source position its function names, or the fill value when it names none.
func picked(_ value: GraphValue, shape: [Int], fill: Double = 0, _ source: ([Int]) -> [Int]?) -> GraphValue {
  return GraphValue(shape: shape) { place in
    guard let from = source(place), from.count == value.shape.count,
      zip(from, value.shape).allSatisfy({ $0.0 >= 0 && $0.0 < $0.1 })
    else { return fill }
    return value[from]
  }
}

func reduced(
  _ value: GraphValue, axes: [Int], keepDimensions: Bool, _ function: ([Double]) -> Double
) -> GraphValue {
  let real = axes.isEmpty ? Array(value.shape.indices) : axes.map { value.axis($0) }
  let flipped = real.map { value.shape.count - 1 - $0 }
  let parts = groups(of: value.shape.reversed(), along: flipped)
  var shape = value.shape
  for axis in real where axis >= 0 && axis < shape.count { shape[axis] = 1 }
  if !keepDimensions { shape = shape.enumerated().filter { !real.contains($0.offset) }.map { $0.element } }
  return GraphValue(shape, parts.map { part in function(part.map { value.values[$0] }) })
}

// Rewrites every line along one axis.
func alongAxis(_ value: GraphValue, _ axis: Int, _ function: ([Double]) -> [Double]) -> GraphValue {
  let flipped = value.shape.count - 1 - value.axis(axis)
  var result = value
  for part in groups(of: value.shape.reversed(), along: [flipped]) {
    for (place, number) in zip(part, function(part.map { value.values[$0] })) { result.values[place] = number }
  }
  return result
}

// Matrix product over the last two dimensions, the leading ones stretched together.
func matrixProduct(
  _ first: GraphValue, transpose transposeFirst: Bool, _ second: GraphValue, transpose transposeSecond: Bool
) throws -> GraphValue {
  let lead = first.shape.count == 1 ? GraphValue([1] + first.shape, first.values) : first
  let trail = second.shape.count == 1 ? GraphValue(second.shape + [1], second.values) : second
  guard lead.shape.count >= 2, trail.shape.count >= 2 else { throw BNNSGraph.Error.unableToExecute }
  let (firstRows, firstColumns) = (lead.shape[lead.shape.count - 2], lead.shape[lead.shape.count - 1])
  let (secondRows, secondColumns) = (trail.shape[trail.shape.count - 2], trail.shape[trail.shape.count - 1])
  let rows = transposeFirst ? firstColumns : firstRows
  let inner = transposeFirst ? firstRows : firstColumns
  let columns = transposeSecond ? secondRows : secondColumns
  guard inner == (transposeSecond ? secondColumns : secondRows) else { throw BNNSGraph.Error.unableToExecute }
  let firstLeading = Array(lead.shape.dropLast(2))
  let secondLeading = Array(trail.shape.dropLast(2))
  let leading = commonShape([firstLeading, secondLeading])
  let matrices = leading.reduce(1, *)
  func starts(_ shape: [Int]) -> [Int] {
    let numbers = GraphValue(shape, (0 ..< shape.reduce(1, *)).map { Double($0) })
    return spread(numbers, to: leading).map { Int($0) }
  }
  let firstStarts = starts(firstLeading)
  let secondStarts = starts(secondLeading)
  var result = [Double](repeating: 0, count: matrices * rows * columns)
  for matrix in 0 ..< matrices {
    let firstStart = firstStarts[matrix] * firstRows * firstColumns
    let secondStart = secondStarts[matrix] * secondRows * secondColumns
    for row in 0 ..< rows {
      for column in 0 ..< columns {
        var total = 0.0
        for index in 0 ..< inner {
          let left = transposeFirst ? index * firstColumns + row : row * firstColumns + index
          let right = transposeSecond ? column * secondColumns + index : index * secondColumns + column
          total += lead.values[firstStart + left] * trail.values[secondStart + right]
        }
        result[matrix * rows * columns + row * columns + column] = total
      }
    }
  }
  var shape = leading + [rows, columns]
  if first.shape.count == 1 { shape.remove(at: shape.count - 2) }
  if second.shape.count == 1 { shape.removeLast() }
  return GraphValue(shape, result)
}
