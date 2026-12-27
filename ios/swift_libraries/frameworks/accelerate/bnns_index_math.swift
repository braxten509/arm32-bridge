// Index arithmetic on packed arrays whose first index runs fastest.
//
// Used by the neural network layers and functions.
// Uses nothing.
//
// Main parts, in order: coordinates, grouping along axes, broadcasting.

func product(_ dimensions: [Int]) -> Int {
  return dimensions.reduce(1, *)
}

// The distance between neighbours along each dimension.
func packedSteps(_ dimensions: [Int]) -> [Int] {
  var steps: [Int] = []
  var step = 1
  for length in dimensions {
    steps.append(step)
    step *= length
  }
  return steps
}

func coordinates(of index: Int, in dimensions: [Int]) -> [Int] {
  var rest = index
  return dimensions.map { length in
    let place = rest % max(length, 1)
    rest /= max(length, 1)
    return place
  }
}

func offset(of place: [Int], in dimensions: [Int]) -> Int {
  return zip(place, packedSteps(dimensions)).reduce(0) { $0 + $1.0 * $1.1 }
}

// Lists of positions that differ only along the given axes, in the order of the other coordinates.
func groups(of dimensions: [Int], along axes: [Int]) -> [[Int]] {
  var kept = dimensions
  for axis in axes where axis >= 0 && axis < kept.count { kept[axis] = 1 }
  var result = [[Int]](repeating: [], count: product(kept))
  for index in 0 ..< product(dimensions) {
    var place = coordinates(of: index, in: dimensions)
    for axis in axes where axis >= 0 && axis < place.count { place[axis] = 0 }
    result[offset(of: place, in: kept)].append(index)
  }
  return result
}

// For every position of the wide shape, the position of the narrow one that is repeated into it.
func broadcastMap(from narrow: [Int], to wide: [Int]) -> [Int] {
  let rank = max(narrow.count, wide.count)
  let small = narrow + [Int](repeating: 1, count: rank - narrow.count)
  let large = wide + [Int](repeating: 1, count: rank - wide.count)
  let steps = packedSteps(small)
  return (0 ..< product(large)).map { index in
    let place = coordinates(of: index, in: large)
    return (0 ..< rank).reduce(0) { total, axis in
      total + (small[axis] == 1 ? 0 : place[axis] * steps[axis])
    }
  }
}

// Sums a wide gradient back into the narrow shape it was repeated from.
func gathered(_ values: [Double], from wide: [Int], to narrow: [Int]) -> [Double] {
  var result = [Double](repeating: 0, count: product(narrow))
  for (index, source) in broadcastMap(from: narrow, to: wide).enumerated() { result[source] += values[index] }
  return result
}
