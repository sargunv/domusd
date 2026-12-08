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
        .map { Reading(trait: trait, field: $0.key, value: $0.value, quality: observed.quality) }
    }
  }
}

struct Reading: Identifiable {
  var trait: TraitKind
  var field: String
  var value: OpenAPIValueContainer
  var quality: Components.Schemas.ValueQuality

  var id: String { "\(trait.rawValue).\(field)" }

  var label: String {
    Self.labels[field] ?? field.replacing("_", with: " ").localizedCapitalized
  }

  var formattedValue: String {
    let unit = Self.units[field]
    switch value.value {
    case let number as Double:
      let digits = number.rounded() == number ? 0 : 1
      return number.formatted(.number.precision(.fractionLength(0...digits)))
        + (unit.map { " \($0)" } ?? "")
    case let number as Int:
      return number.formatted() + (unit.map { " \($0)" } ?? "")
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

  private static let units: [String: String] = [
    "brightness_pct": "%",
    "kelvin": "K",
    "co2_ppm": "ppm",
    "temp_c": "°C",
    "current_temp_c": "°C",
    "target_temp_c": "°C",
    "humidity_pct": "%",
    "voc_ppb": "ppb",
    "pm25_ugm3": "µg/m³",
    "power_w": "W",
    "energy_kwh": "kWh",
  ]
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
