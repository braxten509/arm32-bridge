// Finds the area under a function between two ends.
//
// Used by games that need numeric integrals.
// Uses Accelerate's C integrator.
//
// Main parts, in order: the settings, how to split the interval, errors, integrating.

@_exported import Accelerate

public struct Quadrature {
    public var absoluteTolerance: Double
    public var relativeTolerance: Double
    private let integrator: Integrator

    public init(integrator: Integrator, absoluteTolerance: Double = 1.0e-8, relativeTolerance: Double = 1.0e-2) {
        self.integrator = integrator
        self.absoluteTolerance = absoluteTolerance
        self.relativeTolerance = relativeTolerance
    }

    public enum Integrator {
        case qng
        case qag(pointsPerInterval: QAGPointsPerInterval, maxIntervals: Int)
        case qags(maxIntervals: Int)

        public static let nonAdaptive = Integrator.qng

        public static func adaptive(pointsPerInterval: QAGPointsPerInterval, maxIntervals: Int) -> Integrator {
            .qag(pointsPerInterval: pointsPerInterval, maxIntervals: maxIntervals)
        }

        public static func adaptiveWithSingularities(maxIntervals: Int) -> Integrator {
            .qags(maxIntervals: maxIntervals)
        }
    }

    public struct QAGPointsPerInterval {
        public let points: Int

        public static let fifteen = QAGPointsPerInterval(points: 15)
        public static let twentyOne = QAGPointsPerInterval(points: 21)
        public static let thirtyOne = QAGPointsPerInterval(points: 31)
        public static let fortyOne = QAGPointsPerInterval(points: 41)
        public static let fiftyOne = QAGPointsPerInterval(points: 51)
        public static let sixtyOne = QAGPointsPerInterval(points: 61)
    }

    public enum Error: Swift.Error {
        case generic
        case invalidArgument
        case `internal`
        case integrateMaxEval
        case badIntegrandBehaviour

        public init(quadratureStatus: quadrature_status) {
            switch Int(quadratureStatus.rawValue) {
            case -2: self = .invalidArgument
            case -99: self = .internal
            case -101: self = .integrateMaxEval
            case -102: self = .badIntegrandBehaviour
            default: self = .generic
            }
        }

        public var errorDescription: String {
            switch self {
            case .generic: return "The integration failed."
            case .invalidArgument: return "An argument was not valid."
            case .internal: return "The integrator had an internal error."
            case .integrateMaxEval: return "The integrator needed too many intervals."
            case .badIntegrandBehaviour: return "The function behaves too badly to integrate."
            }
        }
    }

    public func integrate(
        over interval: ClosedRange<Double>,
        integrand: (_ input: UnsafeBufferPointer<Double>, _ result: UnsafeMutableBufferPointer<Double>) -> ()
    ) -> Result<(integralResult: Double, estimatedAbsoluteError: Double), Error> {
        var options = quadrature_integrate_options()
        options.abs_tolerance = absoluteTolerance
        options.rel_tolerance = relativeTolerance
        switch integrator {
        case .qng:
            options.integrator = QUADRATURE_INTEGRATE_QNG
        case .qag(let points, let intervals):
            options.integrator = QUADRATURE_INTEGRATE_QAG
            options.qag_points_per_interval = points.points
            options.max_intervals = intervals
        case .qags(let intervals):
            options.integrator = QUADRATURE_INTEGRATE_QAGS
            options.max_intervals = intervals
        }
        return withoutActuallyEscaping(integrand) { escaped in
            var holder = IntegrandHolder(run: escaped)
            return withUnsafeMutablePointer(to: &holder) { context in
                var function = quadrature_integrate_function(
                    fun: { context, count, input, result in
                        let run = context!.assumingMemoryBound(to: IntegrandHolder.self).pointee.run
                        run(
                            UnsafeBufferPointer(start: input, count: count),
                            UnsafeMutableBufferPointer(start: result, count: count))
                    }, fun_arg: context)
                var status = quadrature_status(0)
                var error = 0.0
                let value = quadrature_integrate(
                    &function, interval.lowerBound, interval.upperBound, &options, &status, &error, 0, nil)
                if status.rawValue != 0 {
                    return .failure(Error(quadratureStatus: status))
                }
                return .success((integralResult: value, estimatedAbsoluteError: error))
            }
        }
    }

    public func integrate(
        over interval: ClosedRange<Double>, integrand: (Double) -> Double
    ) -> Result<(integralResult: Double, estimatedAbsoluteError: Double), Error> {
        integrate(over: interval) { input, result in
            for index in input.indices { result[index] = integrand(input[index]) }
        }
    }
}

private struct IntegrandHolder {
    let run: (UnsafeBufferPointer<Double>, UnsafeMutableBufferPointer<Double>) -> ()
}
