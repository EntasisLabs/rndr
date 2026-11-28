// Usage: swift prism-smoke.swift PID default|drag|tilted|off|tabs OUTPUT.png
// Requires Accessibility + Screen Recording; sends real window input, no bypass.
import Cocoa
import CoreGraphics
let pid = Int32(CommandLine.arguments[1])!
let mode = CommandLine.arguments[2]
let output = CommandLine.arguments[3]
// Native launch registers with AppKit asynchronously. Wait for this exact PID,
// never activate another application or bypass permission checks.
var running:NSRunningApplication? = nil
for _ in 0..<50 {
 running=NSRunningApplication(processIdentifier:pid)
 if running != nil {break}
 usleep(100000)
}
guard let app=running else {fatalError("application did not register for PID \(pid)")}
app.activate(options: [.activateAllWindows])
usleep(300000)
let windows=CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],kCGNullWindowID) as! [[String:Any]]
guard let win=windows.first(where:{($0[kCGWindowOwnerPID as String] as? Int32)==pid && ($0[kCGWindowLayer as String] as? Int)==0}) else {fatalError("no visible window")}
let id=win[kCGWindowNumber as String] as! Int
let b=CGRect(dictionaryRepresentation:win[kCGWindowBounds as String] as! CFDictionary)!
print("pid=\(pid) window=\(id) bounds=\(b) mode=\(mode)")
func mouse(_ type:CGEventType,_ x:Double,_ y:Double) {
 let p=CGPoint(x:b.minX+x,y:b.minY+32+y)
 CGEvent(mouseEventSource:nil,mouseType:type,mouseCursorPosition:p,mouseButton:.left)!.post(tap:.cghidEventTap)
 usleep(30000)
}
func key(_ code:CGKeyCode) {
 CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:true)!.postToPid(pid)
 CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:false)!.postToPid(pid)
 usleep(200000)
}
// Wake the existing native runner if its first frame awaits input.
mouse(.leftMouseDown,480,35);mouse(.leftMouseUp,480,35)
key(15) // R reset
switch mode {
 case "drag":
  mouse(.leftMouseDown,420,300)
  for i in 1...12 {mouse(.leftMouseDragged,420+Double(i)*5,300)}
  mouse(.leftMouseUp,480,300)
 case "tilted":
  mouse(.leftMouseDown,420,300)
  for i in 1...12 {mouse(.leftMouseDragged,420,300+Double(i)*6.545)}
  mouse(.leftMouseUp,420,378.54)
 case "off":key(2) // D
 case "tabs":
  for x in [650.0,815.0,970.0,480.0] {mouse(.leftMouseDown,x,35);mouse(.leftMouseUp,x,35);usleep(200000)}
 default:break
}
usleep(500000)
let task=Process();task.executableURL=URL(fileURLWithPath:"/usr/sbin/screencapture")
task.arguments=["-x","-l",String(id),output];try task.run();task.waitUntilExit()
if task.terminationStatus != 0 {fatalError("screencapture failed")}
