// Recurrent graph layers: plain, gated and long short term memory, over a sequence.
//
// Used by games that build graphs.
// Uses the graph values.
//
// Main parts, in order: the cell pieces, the plain layer, the gated layer, the memory layers.

import Foundation

private func activate(_ x: Double, _ function: BNNSGraph.Builder.Activation) -> Double {
  switch function {
  case .hardSigmoid: return Swift.min(Swift.max(0.2 * x + 0.5, 0), 1)
  case .linear: return x
  case .relu: return Swift.max(x, 0)
  case .scaledTanh: return tanh(x)
  case .sigmoid: return 1 / (1 + Swift._exp(-x))
  case .tanh: return tanh(x)
  }
}

// One gate block of the weighted sum of the input and the previous state, plus its bias.
private struct Gates {
  var input: GraphValue
  var state: GraphValue
  var bias: GraphValue
  var width: Int
  var hidden: Int

  func sum(block: Int, unit: Int, _ x: [Double], _ previous: [Double]) -> Double {
    let row = block * hidden + unit
    var total = row < bias.count ? bias.values[row] : 0
    for index in 0 ..< width { total += input.values[row * width + index] * x[index] }
    for index in 0 ..< hidden { total += state.values[row * hidden + index] * previous[index] }
    return total
  }
}

// Runs a cell over time for every batch member; the sequence is time, batch, features.
private func sequence(
  _ x: GraphValue, start: GraphValue, memory: GraphValue?, hidden: Int, reverse: Bool,
  cell: (_ x: [Double], _ state: [Double], _ memory: [Double]) -> (state: [Double], memory: [Double])
) -> (output: [Double], state: [Double], memory: [Double]) {
  let (time, batch, width) = (x.shape[0], x.shape[1], x.shape[2])
  var output = [Double](repeating: 0, count: time * batch * hidden)
  var lastState: [Double] = []
  var lastMemory: [Double] = []
  for member in 0 ..< batch {
    var state = Array(start.values[member * hidden ..< (member + 1) * hidden])
    var kept = memory.map { Array($0.values[member * hidden ..< (member + 1) * hidden]) } ?? state
    for number in 0 ..< time {
      let step = reverse ? time - 1 - number : number
      let at = (step * batch + member) * width
      (state, kept) = cell(Array(x.values[at ..< at + width]), state, kept)
      for unit in 0 ..< hidden { output[(step * batch + member) * hidden + unit] = state[unit] }
    }
    lastState += state
    lastMemory += kept
  }
  return (output, lastState, lastMemory)
}

private func memoryCell(
  _ gates: Gates, _ activation: BNNSGraph.Builder.Activation, _ recurrent: BNNSGraph.Builder.Activation,
  _ cellActivation: BNNSGraph.Builder.Activation
) -> ([Double], [Double], [Double]) -> (state: [Double], memory: [Double]) {
  // The gate blocks are input, forget, output, then the new content.
  return { x, state, memory in
    var newState = state
    var newMemory = memory
    for unit in 0 ..< gates.hidden {
      let entry = activate(gates.sum(block: 0, unit: unit, x, state), recurrent)
      let forget = activate(gates.sum(block: 1, unit: unit, x, state), recurrent)
      let leave = activate(gates.sum(block: 2, unit: unit, x, state), recurrent)
      let content = activate(gates.sum(block: 3, unit: unit, x, state), activation)
      newMemory[unit] = forget * memory[unit] + entry * content
      newState[unit] = leave * activate(newMemory[unit], cellActivation)
    }
    return (newState, newMemory)
  }
}

private enum RecurrentPart {
  case output
  case state
  case memory
}

private func shaped(
  _ part: RecurrentPart, _ run: (output: [Double], state: [Double], memory: [Double]), time: Int, batch: Int,
  hidden: Int, outputSequence: Bool
) -> GraphValue {
  switch part {
  case .output:
    if outputSequence { return GraphValue([time, batch, hidden], run.output) }
    return GraphValue([1, batch, hidden], run.state)
  case .state: return GraphValue([1, batch, hidden], run.state)
  case .memory: return GraphValue([1, batch, hidden], run.memory)
  }
}

extension BNNSGraph.Builder.Tensor {
  private func part(
    _ others: [GraphNode], _ which: RecurrentPart,
    _ run: @escaping (RecurrentPart, [GraphValue]) throws -> GraphValue
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step(others) { inputs in
      guard inputs[0].shape.count == 3 else { throw BNNSGraph.Error.unableToExecute }
      return try run(which, inputs)
    }
  }

  public func rnn(
    initialHiddenStates: BNNSGraph.Builder.Tensor<T>, inputHiddenWeight: BNNSGraph.Builder.Tensor<T>,
    hiddenHiddenWeight: BNNSGraph.Builder.Tensor<T>, bias: BNNSGraph.Builder.Tensor<T>,
    direction: BNNSGraph.Builder.Direction, activation: BNNSGraph.Builder.Activation, outputSequence: Bool
  ) -> (output: BNNSGraph.Builder.Tensor<T>, hiddenStates: BNNSGraph.Builder.Tensor<T>) {
    let others = [initialHiddenStates.node, inputHiddenWeight.node, hiddenHiddenWeight.node, bias.node]
    let run = { (which: RecurrentPart, inputs: [GraphValue]) throws -> GraphValue in
      let x = inputs[0]
      let width = x.shape[2]
      let hidden = inputs[2].count / Swift.max(width, 1)
      let gates = Gates(input: inputs[2], state: inputs[3], bias: inputs[4], width: width, hidden: hidden)
      let result = sequence(
        x, start: inputs[1], memory: nil, hidden: hidden, reverse: direction == .reverse
      ) { value, state, kept in
        ((0 ..< hidden).map { activate(gates.sum(block: 0, unit: $0, value, state), activation) }, kept)
      }
      return shaped(
        which, result, time: x.shape[0], batch: x.shape[1], hidden: hidden, outputSequence: outputSequence)
    }
    return (part(others, .output, run), part(others, .state, run))
  }

  public func gru(
    initialHiddenStates: BNNSGraph.Builder.Tensor<T>, inputHiddenWeight: BNNSGraph.Builder.Tensor<T>,
    hiddenHiddenWeight: BNNSGraph.Builder.Tensor<T>, bias: BNNSGraph.Builder.Tensor<T>,
    inputBias: BNNSGraph.Builder.Tensor<T>, direction: BNNSGraph.Builder.Direction,
    activation: BNNSGraph.Builder.Activation, recurrentActivation: BNNSGraph.Builder.Activation,
    applyResetGateAfterMatMul: Bool, outputSequence: Bool
  ) -> (output: BNNSGraph.Builder.Tensor<T>, hiddenStates: BNNSGraph.Builder.Tensor<T>) {
    let others = [
      initialHiddenStates.node, inputHiddenWeight.node, hiddenHiddenWeight.node, bias.node, inputBias.node
    ]
    let run = { (which: RecurrentPart, inputs: [GraphValue]) throws -> GraphValue in
      let x = inputs[0]
      let width = x.shape[2]
      let hidden = inputs[2].count / Swift.max(3 * width, 1)
      // The gate blocks are update, reset, then the new content.
      let gates = Gates(input: inputs[2], state: inputs[3], bias: inputs[4], width: width, hidden: hidden)
      let extra = inputs[5]
      let result = sequence(
        x, start: inputs[1], memory: nil, hidden: hidden, reverse: direction == .reverse
      ) { value, state, kept in
        func gate(_ block: Int, _ unit: Int, _ previous: [Double]) -> Double {
          let row = block * hidden + unit
          return gates.sum(block: block, unit: unit, value, previous) + (row < extra.count ? extra.values[row] : 0)
        }
        let update = (0 ..< hidden).map { activate(gate(0, $0, state), recurrentActivation) }
        let reset = (0 ..< hidden).map { activate(gate(1, $0, state), recurrentActivation) }
        let next = (0 ..< hidden).map { unit -> Double in
          var total: Double
          if applyResetGateAfterMatMul {
            // Each weighted old value is reset after the product.
            let silent = [Double](repeating: 0, count: hidden)
            total = gate(2, unit, silent)
            for index in 0 ..< hidden {
              total += reset[unit] * gates.state.values[(2 * hidden + unit) * hidden + index] * state[index]
            }
          } else {
            total = gate(2, unit, zip(reset, state).map { $0 * $1 })
          }
          return (1 - update[unit]) * state[unit] + update[unit] * activate(total, activation)
        }
        return (next, kept)
      }
      return shaped(
        which, result, time: x.shape[0], batch: x.shape[1], hidden: hidden, outputSequence: outputSequence)
    }
    return (part(others, .output, run), part(others, .state, run))
  }

  public func lstm(
    initialHiddenStates: BNNSGraph.Builder.Tensor<T>, initialCellStates: BNNSGraph.Builder.Tensor<T>,
    inputHiddenWeight: BNNSGraph.Builder.Tensor<T>, hiddenHiddenWeight: BNNSGraph.Builder.Tensor<T>,
    bias: BNNSGraph.Builder.Tensor<T>, direction: BNNSGraph.Builder.Direction,
    activation: BNNSGraph.Builder.Activation, recurrentActivation: BNNSGraph.Builder.Activation,
    cellActivation: BNNSGraph.Builder.Activation, outputSequence: Bool
  ) -> (
    output: BNNSGraph.Builder.Tensor<T>, hiddenStates: BNNSGraph.Builder.Tensor<T>,
    memoryStates: BNNSGraph.Builder.Tensor<T>
  ) {
    let others = [
      initialHiddenStates.node, initialCellStates.node, inputHiddenWeight.node, hiddenHiddenWeight.node, bias.node
    ]
    let run = { (which: RecurrentPart, inputs: [GraphValue]) throws -> GraphValue in
      let x = inputs[0]
      let width = x.shape[2]
      let hidden = inputs[3].count / Swift.max(4 * width, 1)
      let gates = Gates(input: inputs[3], state: inputs[4], bias: inputs[5], width: width, hidden: hidden)
      let result = sequence(
        x, start: inputs[1], memory: inputs[2], hidden: hidden, reverse: direction == .reverse,
        cell: memoryCell(gates, activation, recurrentActivation, cellActivation))
      return shaped(
        which, result, time: x.shape[0], batch: x.shape[1], hidden: hidden, outputSequence: outputSequence)
    }
    return (part(others, .output, run), part(others, .state, run), part(others, .memory, run))
  }

  // Starting states hold the forward direction first, then the backward one; outputs are side by side.
  public func bidirectionalLSTM(
    initialHiddenStates: BNNSGraph.Builder.Tensor<T>, initialCellStates: BNNSGraph.Builder.Tensor<T>,
    inputHiddenWeight: BNNSGraph.Builder.Tensor<T>, hiddenHiddenWeight: BNNSGraph.Builder.Tensor<T>,
    bias: BNNSGraph.Builder.Tensor<T>, inputHiddenWeightBack: BNNSGraph.Builder.Tensor<T>,
    hiddenHiddenWeightBack: BNNSGraph.Builder.Tensor<T>, biasBack: BNNSGraph.Builder.Tensor<T>,
    activation: BNNSGraph.Builder.Activation, recurrentActivation: BNNSGraph.Builder.Activation,
    cellActivation: BNNSGraph.Builder.Activation, outputSequence: Bool
  ) -> (
    output: BNNSGraph.Builder.Tensor<T>, hiddenStates: BNNSGraph.Builder.Tensor<T>,
    memoryStates: BNNSGraph.Builder.Tensor<T>
  ) {
    let others = [
      initialHiddenStates.node, initialCellStates.node, inputHiddenWeight.node, hiddenHiddenWeight.node, bias.node,
      inputHiddenWeightBack.node, hiddenHiddenWeightBack.node, biasBack.node
    ]
    let run = { (which: RecurrentPart, inputs: [GraphValue]) throws -> GraphValue in
      let x = inputs[0]
      let (time, batch, width) = (x.shape[0], x.shape[1], x.shape[2])
      let hidden = inputs[3].count / Swift.max(4 * width, 1)
      let runs = [false, true].map { reverse -> (output: [Double], state: [Double], memory: [Double]) in
        let first = reverse ? 6 : 3
        let gates = Gates(
          input: inputs[first], state: inputs[first + 1], bias: inputs[first + 2], width: width, hidden: hidden)
        let offset = reverse ? batch * hidden : 0
        let start = GraphValue([batch, hidden], Array(inputs[1].values[offset ..< offset + batch * hidden]))
        let memory = GraphValue([batch, hidden], Array(inputs[2].values[offset ..< offset + batch * hidden]))
        return sequence(
          x, start: start, memory: memory, hidden: hidden, reverse: reverse,
          cell: memoryCell(gates, activation, recurrentActivation, cellActivation))
      }
      let ends = GraphValue([2, batch, hidden], runs[0].state + runs[1].state)
      switch which {
      case .state: return ends
      case .memory: return GraphValue([2, batch, hidden], runs[0].memory + runs[1].memory)
      case .output:
        let steps = outputSequence ? time : 1
        var joined: [Double] = []
        for step in 0 ..< steps {
          for member in 0 ..< batch {
            for run in runs {
              let values = outputSequence ? run.output : run.state
              let at = (step * batch + member) * hidden
              joined += values[at ..< at + hidden]
            }
          }
        }
        return GraphValue([steps, batch, 2 * hidden], joined)
      }
    }
    return (part(others, .output, run), part(others, .state, run), part(others, .memory, run))
  }
}
