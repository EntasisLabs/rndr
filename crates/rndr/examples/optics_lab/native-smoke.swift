// macOS native smoke aid. Requires Accessibility / Screen Recording permission.
// Usage: swift native-smoke.swift PID [scroll|drag|match|reset|prism]
// See README.md; no application or renderer testing bypass.
import Cocoa
import CoreGraphics
let pid = Int32(CommandLine.arguments[1])!
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],kCGNullWindowID) as! [[String:Any]]
let win = windows.first { ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 }!
let id = win[kCGWindowNumber as String] as! Int
let b = CGRect(dictionaryRepresentation:win[kCGWindowBounds as String] as! CFDictionary)!
print("window=\(id) bounds=\(b)")
func mouse(_ type: CGEventType,_ x:Double,_ y:Double) {
 let p=CGPoint(x:b.minX+x,y:b.minY+32+y)
 CGEvent(mouseEventSource:nil,mouseType:type,mouseCursorPosition:p,mouseButton:.left)!.post(tap:.cghidEventTap)
 usleep(30000)
}
if CommandLine.arguments.count > 2 {
 switch CommandLine.arguments[2] {
 case "drag":
  mouse(.leftMouseDown,550,390)
  for i in 1...12 {mouse(.leftMouseDragged,550+Double(i)*8,390+Double(i)*3)}
  mouse(.leftMouseUp,646,426)
 case "scroll":
  mouse(.mouseMoved,800,450)
  CGEvent(scrollWheelEvent2Source:nil,units:.pixel,wheelCount:1,wheel1:72,wheel2:0,wheel3:0)!.post(tap:.cghidEventTap)
 case "match":mouse(.leftMouseDown,130,80);mouse(.leftMouseUp,130,80)
 case "reset":mouse(.leftMouseDown,300,80);mouse(.leftMouseUp,300,80)
 case "prism":mouse(.leftMouseDown,480,35);mouse(.leftMouseUp,480,35)
 default:break
 }
}
