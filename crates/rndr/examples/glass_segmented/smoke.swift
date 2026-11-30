// Window-scoped macOS native smoke helper. Requires Accessibility permission.
// swift -module-cache-path target/swift-cache crates/rndr/examples/glass_segmented/smoke.swift PID ACTION
import Cocoa
import CoreGraphics
let pid = Int32(CommandLine.arguments[1])!
let action = CommandLine.arguments[2]
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],kCGNullWindowID) as! [[String:Any]]
guard let win = windows.first(where: { ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 }) else { fatalError("No on-screen example window") }
let bounds = CGRect(dictionaryRepresentation:win[kCGWindowBounds as String] as! CFDictionary)!
let id = win[kCGWindowNumber as String] as! Int
print("pid=\(pid) window=\(id) bounds=\(bounds) action=\(action)")
if action == "focus" {
 NSRunningApplication(processIdentifier:pid)?.activate(options:[])
 usleep(300000)
} else if action.hasPrefix("key:") {
 let codes:[String:CGKeyCode] = ["tab":48,"left":123,"right":124,"home":115,"end":119,"enter":36,"space":49]
 for name in action.dropFirst(4).split(separator:",").map(String.init) {
  guard let code=codes[name == "shift-tab" ? "tab" : name] else { fatalError("Unknown key") }
  for down in [true,false] {
   let event=CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:down)!
   if name == "shift-tab" { event.flags = .maskShift }
   event.postToPid(pid)
  }
  usleep(100000)
 }
} else if action.hasPrefix("click:") {
 let xy=action.dropFirst(6).split(separator:",").map { Double($0)! }
 let p=CGPoint(x:bounds.minX+xy[0],y:bounds.minY+32+xy[1])
 for type in [CGEventType.leftMouseDown,.leftMouseUp] {
  CGEvent(mouseEventSource:nil,mouseType:type,mouseCursorPosition:p,mouseButton:.left)!.post(tap:.cghidEventTap)
  usleep(60000)
 }
} else { fatalError("Expected focus, key:names or click:x,y") }
