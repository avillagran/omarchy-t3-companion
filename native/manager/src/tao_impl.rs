use tao::{event::{Event, StartCause},event_loop::{ControlFlow, EventLoopBuilder}};
use tray_icon::{menu::{Menu, MenuEvent, MenuItem},TrayIconBuilder, TrayIconEvent, MouseButton, MouseButtonState};
use serde_json::{Value,json};
enum Input { Menu(MenuEvent), Tray(TrayIconEvent), Command(Value) }
pub fn run(actions:std::sync::mpsc::Sender<String>,commands:std::sync::mpsc::Receiver<serde_json::Value>){
 let events=EventLoopBuilder::<Input>::with_user_event().build();
 let proxy=events.create_proxy();MenuEvent::set_event_handler(Some(move|e|{let _=proxy.send_event(Input::Menu(e));}));
 let proxy=events.create_proxy();TrayIconEvent::set_event_handler(Some(move|e|{let _=proxy.send_event(Input::Tray(e));}));
 let proxy=events.create_proxy();std::thread::spawn(move||{for value in commands{let _=proxy.send_event(Input::Command(value));}let _=proxy.send_event(Input::Command(json!({"type":"quit"})));});
 let emit=move|action:&str|{let _=actions.send(action.into());};
 let menu=Menu::new();
 let status=MenuItem::new("T3 · Benchmark",false,None);
 let open=MenuItem::new("Abrir T3",true,None);let panel=MenuItem::new("Hilos recientes",true,None);
 let app_default=MenuItem::new("Clic → abrir T3",true,None);let panel_default=MenuItem::new("Clic → hilos recientes",true,None);let quit=MenuItem::new("Salir del gestor",true,None);
 menu.append_items(&[&status,&open,&panel,&app_default,&panel_default,&quit]).unwrap();
 let mut icon=None;let mut default_action="panel".to_string();
 events.run(move|event,_,control|{*control=ControlFlow::Wait;match event{
 Event::NewEvents(StartCause::Init)=>{
  let mut pixels=vec![0u8;32*32*4];for y in 4..28{for x in 4..28{let p=(y*32+x)*4;pixels[p]=100;pixels[p+1]=150;pixels[p+2]=245;pixels[p+3]=255;}}
  icon=Some(TrayIconBuilder::new().with_menu(Box::new(menu.clone())).with_tooltip("T3 companion benchmark").with_icon(tray_icon::Icon::from_rgba(pixels,32,32).unwrap()).build().unwrap());
  emit("@ready");
 },
 Event::UserEvent(Input::Menu(e))=>{if e.id==open.id(){emit("app")}else if e.id==panel.id(){emit("panel")}else if e.id==app_default.id(){default_action="app".into();emit("default-app")}else if e.id==panel_default.id(){default_action="panel".into();emit("default-panel")}else if e.id==quit.id(){emit("quit");icon.take();*control=ControlFlow::Exit;}},
 Event::UserEvent(Input::Tray(TrayIconEvent::Click{button:MouseButton::Left,button_state:MouseButtonState::Up,..}))=>emit(&default_action),
 Event::UserEvent(Input::Command(v))=>{if v["type"]=="quit"{icon.take();*control=ControlFlow::Exit;}else if v["type"]=="summary"{if let Some(text)=v["summary"].as_str(){status.set_text(text);if let Some(tray)=&icon{let _=tray.set_tooltip(Some(text));}}if let Some(a)=v["defaultAction"].as_str(){default_action=a.into();}}},
 _=>{}
 } });
}
