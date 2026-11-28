// Window-scoped native macOS input/capture helper. Accessibility permission is
// required for input; screen-recording permission may be needed for capture.
// swift -module-cache-path target/swift-cache .../smoke.swift PID ACTION
import Cocoa
import CoreGraphics
import ImageIO
let pid=Int32(CommandLine.arguments[1])!
let action=CommandLine.arguments[2]
let windows=CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],kCGNullWindowID) as! [[String:Any]]
guard let win=windows.first(where:{($0[kCGWindowOwnerPID as String] as? Int32)==pid && ($0[kCGWindowLayer as String] as? Int)==0}) else {fatalError("No on-screen example window")}
let bounds=CGRect(dictionaryRepresentation:win[kCGWindowBounds as String] as! CFDictionary)!
let id=win[kCGWindowNumber as String] as! Int
print("pid=\(pid) window=\(id) bounds=\(bounds) action=\(action)")
func point(_ x:Double,_ y:Double)->CGPoint {CGPoint(x:bounds.minX+x,y:bounds.minY+32+y)}
func mouse(_ type:CGEventType,_ p:CGPoint){CGEvent(mouseEventSource:nil,mouseType:type,mouseCursorPosition:p,mouseButton:.left)!.post(tap:.cghidEventTap);usleep(60000)}
if action=="focus" {NSRunningApplication(processIdentifier:pid)?.activate(options:[]);usleep(300000)}
else if action.hasPrefix("key:") {
 let codes:[String:CGKeyCode]=["f2":120,"f3":99,"f4":118,"f5":96,"f9":101,"f10":109,"f11":103,"f6":97,"f7":98,"f8":100,"tab":48,"left":123,"right":124,"up":126,"down":125,"home":115,"end":119,"pageup":116,"pagedown":121,"enter":36,"space":49]
 for name in action.dropFirst(4).split(separator:",").map(String.init) {
  guard let code=codes[name=="shift-tab" ? "tab":name] else {fatalError("Unknown key")}
  for down in [true,false] {let event=CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:down)!;if name=="shift-tab" {event.flags = .maskShift};event.postToPid(pid)}
  usleep(100000)
 }
} else if action.hasPrefix("click:") {
 let xy=action.dropFirst(6).split(separator:",").map{Double($0)!};let p=point(xy[0],xy[1]);mouse(.mouseMoved,p);mouse(.leftMouseDown,p);mouse(.leftMouseUp,p)
} else if action.hasPrefix("drag:") {
 let v=action.dropFirst(5).split(separator:",").map{Double($0)!};mouse(.mouseMoved,point(v[0],v[1]));mouse(.leftMouseDown,point(v[0],v[1]));
 for i in 1...12 {let f=Double(i)/12;mouse(.leftMouseDragged,point(v[0]+(v[2]-v[0])*f,v[1]+(v[3]-v[1])*f))}
 mouse(.leftMouseUp,point(v[2],v[3]))
} else if action.hasPrefix("wheel:") {
 let v=action.dropFirst(6).split(separator:",").map{Double($0)!};mouse(.mouseMoved,point(v[0],v[1]));let event=CGEvent(scrollWheelEvent2Source:nil,units:.pixel,wheelCount:1,wheel1:Int32(v[2]),wheel2:0,wheel3:0)!;event.location=point(v[0],v[1]);event.post(tap:.cghidEventTap);usleep(200000)
} else if action.hasPrefix("capture:") {
 let path=String(action.dropFirst(8));let task=Process();task.executableURL=URL(fileURLWithPath:"/usr/sbin/screencapture");task.arguments=["-x","-l",String(id),path];try task.run();task.waitUntilExit();if task.terminationStatus != 0 {fatalError("screencapture failed")}
} else {fatalError("Expected focus, key:names, click:x,y, drag:x,y,x,y, wheel:x,y,dy or capture:path")}
