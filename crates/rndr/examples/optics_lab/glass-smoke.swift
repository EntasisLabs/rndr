// Window-scoped Glass Bench smoke. macOS Accessibility + Screen Recording required.
// swift glass-smoke.swift PID [focus|key:4|lamp|body|merge|separate|shape|click4]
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
 usleep(60000)
}
func drag(_ a:CGPoint,_ b:CGPoint) {
 mouse(.leftMouseDown,a.x,a.y)
 for i in 1...12 {let t=Double(i)/12;mouse(.leftMouseDragged,a.x+(b.x-a.x)*t,a.y+(b.y-a.y)*t)}
 mouse(.leftMouseUp,b.x,b.y)
}
if CommandLine.arguments.count > 2 {
 let action=CommandLine.arguments[2]
 if action == "focus" {NSRunningApplication(processIdentifier:pid)?.activate(options:[]);usleep(300000)}
 if action.hasPrefix("key:") {
  let keys:[Character:CGKeyCode] = ["1":18,"2":19,"3":20,"4":21,"i":34,"b":11,"n":45,"t":17,"u":32,"a":0,"d":2,"r":15,"f":3,"c":8,"v":9,"j":38,"k":40,"[":33,"]":30]
  for ch in action.dropFirst(4) {if let code=keys[ch] {CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:true)!.postToPid(pid);CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:false)!.postToPid(pid);usleep(180000)}}
 }
 switch action {
 case "lamp":drag(CGPoint(x:350,y:260),CGPoint(x:560,y:230))
 case "body":drag(CGPoint(x:460,y:355),CGPoint(x:500,y:375))
 case "merge":drag(CGPoint(x:740,y:365),CGPoint(x:620,y:355))
 case "separate":drag(CGPoint(x:620,y:355),CGPoint(x:800,y:370))
 case "shape":drag(CGPoint(x:578,y:355),CGPoint(x:608,y:355))
 case "offset-lamp":drag(CGPoint(x:365,y:270),CGPoint(x:405,y:295))
 case "offset-body":drag(CGPoint(x:480,y:365),CGPoint(x:493,y:372))
 case "cancel":
  mouse(.leftMouseDown,480,365);mouse(.leftMouseDragged,510,380)
  // Focus loss must cancel at the last known point and settle; no mouse-up yet.
  NSWorkspace.shared.runningApplications.first { $0.bundleIdentifier == "com.apple.finder" }?.activate(options:[])
  usleep(400000);mouse(.leftMouseUp,510,380)
  NSRunningApplication(processIdentifier:pid)?.activate(options:[])
 case "burst-lamp":
  mouse(.leftMouseDown,365,270)
  for i in 1...40 {
   let p=CGPoint(x:b.minX+365+Double(i),y:b.minY+32+270+Double(i)/2)
   CGEvent(mouseEventSource:nil,mouseType:.leftMouseDragged,mouseCursorPosition:p,mouseButton:.left)!.post(tap:.cghidEventTap)
   usleep(4000)
  }
  mouse(.leftMouseUp,406,291)
 case "click4":mouse(.leftMouseDown,970,35);mouse(.leftMouseUp,970,35)
 default:break
 }
}
