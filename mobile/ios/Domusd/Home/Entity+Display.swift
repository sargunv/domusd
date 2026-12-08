import DomusKit
import Foundation
import OpenAPIRuntime

extension Entity {
  /// An SF Symbol for the entity's main trait.
  var symbolName: String {
    if has(.dimmable) || has(.colorTemp) || has(.colorRgb) { return "lightbulb" }
    if has(.mediaPlayer) {
      return tags.contains("tv") || id.hasSuffix(".tv") ? "tv" : "hifispeaker"
    }
    if has(.climate) { return "thermometer.medium" }
    if has(.airQuality) { return "aqi.medium" }
    if has(.contactSensor) { return "door.left.hand.closed" }
    if has(.binarySensor) { return "sensor" }
    if has(.energyMeter) { return "bolt" }
    if has(.button) || has(.triggerOnly) { return "button.programmable" }
    if has(.number) { return "slider.horizontal.3" }
    if has(.select) { return "list.bullet" }
    if has(.switchable) { return "powerplug" }
    return "square.dashed"
  }

  /// Every reported field across the entity's traits, in declared order.
  var readings: [Reading] {
    declaredTraits.flatMap { trait -> [Reading] in
      guard let observed = observed(trait) else { return [] }
      return observed.value.additionalProperties
        .filter { $0.key != "kind" }
        .sorted { $0.key < $1.key }
        .map {
          Reading(
            trait: trait, field: $0.key, value: $0.value, quality: observed.quality,
            unit: trait == .number ? numberSettings.unit : nil)
        }
    }
  }
}

struct Reading: Identifiable {
  var trait: TraitKind
  var field: String
  var value: OpenAPIValueContainer
  var quality: Components.Schemas.ValueQuality
  /// The unit an entity declares for its value, as for a `number`.
  var unit: String?

  var id: String { "\(trait.rawValue).\(field)" }

  var label: String {
    if trait == .number, field == "value" { return trait.label }
    return Self.labels[field] ?? field.replacing("_", with: " ").localizedCapitalized
  }

  /// The value with its unit, temperatures in the home's unit.
  func formattedValue(temperatureUnit: UnitTemperature) -> String {
    switch value.value {
    case let number as Double:
      return format(number, temperatureUnit: temperatureUnit)
    case let number as Int:
      return format(Double(number), temperatureUnit: temperatureUnit)
    case let flag as Bool:
      return flag ? String(localized: "Yes") : String(localized: "No")
    case let text as String:
      return text.replacing("_", with: " ").localizedCapitalized
    case nil:
      return "—"
    default:
      return String(describing: value.value ?? "")
    }
  }

  private func format(_ number: Double, temperatureUnit: UnitTemperature) -> String {
    let numberStyle = FloatingPointFormatStyle<Double>.number.precision(.fractionLength(0...1))
    func measurement<U: Dimension>(_ unit: U, shownIn shown: U? = nil) -> String {
      var measurement = Measurement(value: number, unit: unit)
      if let shown { measurement.convert(to: shown) }
      return measurement.formatted(
        .measurement(width: .abbreviated, usage: .asProvided, numberFormatStyle: numberStyle))
    }
    switch field {
    case "brightness_pct", "humidity_pct":
      return (number / 100).formatted(.percent.precision(.fractionLength(0...1)))
    case "temp_c", "current_temp_c", "target_temp_c":
      return measurement(UnitTemperature.celsius, shownIn: temperatureUnit)
    case "kelvin":
      return measurement(UnitTemperature.kelvin)
    case "co2_ppm":
      return measurement(UnitDispersion.partsPerMillion)
    case "power_w":
      return measurement(UnitPower.watts)
    case "energy_kwh":
      return measurement(UnitEnergy.kilowattHours)
    // Foundation has no units for these.
    case "voc_ppb":
      return "\(number.formatted(numberStyle)) ppb"
    case "pm25_ugm3":
      return "\(number.formatted(numberStyle)) µg/m³"
    default:
      return number.formatted(withUnit: unit)
    }
  }

  private static let labels: [String: String] = [
    "on": String(localized: "Power"),
    "brightness_pct": String(localized: "Brightness"),
    "kelvin": String(localized: "Color Temperature"),
    "co2_ppm": String(localized: "CO₂"),
    "temp_c": String(localized: "Temperature"),
    "current_temp_c": String(localized: "Temperature"),
    "target_temp_c": String(localized: "Target"),
    "humidity_pct": String(localized: "Humidity"),
    "voc_ppb": String(localized: "VOC"),
    "pm25_ugm3": String(localized: "PM2.5"),
    "power_w": String(localized: "Power"),
    "energy_kwh": String(localized: "Energy"),
    "volume": String(localized: "Volume"),
  ]
}

extension Double {
  /// The number with an entity's declared unit, such as "5 h".
  func formatted(withUnit unit: String?) -> String {
    let number = formatted(.number.precision(.fractionLength(0...2)))
    guard let unit else { return number }
    return "\(number) \(unit)"
  }
}

extension TraitKind {
  var label: String {
    switch self {
    case .switchable: String(localized: "Power")
    case .dimmable: String(localized: "Brightness")
    case .colorTemp: String(localized: "Color Temperature")
    case .colorRgb: String(localized: "Color")
    case .contactSensor: String(localized: "Contact")
    case .button: String(localized: "Button")
    case .airQuality: String(localized: "Air Quality")
    case .mediaPlayer: String(localized: "Media")
    case .climate: String(localized: "Climate")
    case .energyMeter: String(localized: "Energy")
    case .sensor: String(localized: "Sensor")
    case .binarySensor: String(localized: "Presence")
    case .triggerOnly: String(localized: "Trigger")
    case .number: String(localized: "Value")
    case .select: String(localized: "Selection")
    }
  }
}

extension Components.Schemas.LeasePriority {
  var label: String {
    switch self {
    case .automation: String(localized: "Automation")
    case .agent: String(localized: "Steward")
    case .manual: String(localized: "Manual")
    }
  }
}
