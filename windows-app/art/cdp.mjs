// usage: node cdp.mjs script.mjs  ; helper lib
export async function attach(port=9333){
  let t; for(let i=0;i<60;i++){try{t=(await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(x=>x.type==='page'&&!x.url.startsWith('about:'));if(t)break}catch{} await new Promise(r=>setTimeout(r,250))}
  const ws=new WebSocket(t.webSocketDebuggerUrl); await new Promise(r=>ws.onopen=r);
  let n=0;const wait=new Map(),ev=[];
  ws.onmessage=m=>{const d=JSON.parse(m.data);if(d.id){const w=wait.get(d.id);wait.delete(d.id);d.error?w[1](new Error(JSON.stringify(d.error))):w[0](d.result)}else ev.push(d)};
  const send=(method,params={})=>new Promise((a,b)=>{wait.set(++n,[a,b]);ws.send(JSON.stringify({id:n,method,params}))});
  const js=async(e)=>{const r=await send('Runtime.evaluate',{expression:e,awaitPromise:true,returnByValue:true,userGesture:true});if(r.exceptionDetails)throw new Error(JSON.stringify(r.exceptionDetails));return r.result.value};
  return {send,js,ev,url:t.url,close:()=>ws.close(),sleep:ms=>new Promise(r=>setTimeout(r,ms))};
}
