// The part of a page's first script (pages.ts) that keeps the page's own scrolling inside it.

/** How long after the owner's press on a page its script may scroll what the page is shown in. */
export const PAGE_SCROLL_WINDOW = 1_000;

/**
 * A browser scrolls every box around an element brought into view or focused, the chat around the
 * page's frame too. Here that happens only right after the owner's own press on the page (a click,
 * a tap that is no scroll, a key); at any other time a page's script scrolls inside the page alone.
 * What it does then: `scrollIntoView` and `focus` scroll the page's own boxes as the browser would,
 * a dialog or popover opens and is focused where it stands, and a form that is not valid says so to
 * the page's code without being shown. A changed `location.hash` cannot be held here: the page says
 * it `jumped`, and the host puts the chat back. Runs inside the first script, which has `port`.
 */
export const PAGE_SCROLL = `
var press=0;
["pointerup","click","keydown"].forEach(function(kind){addEventListener(kind,function(e){if(e.isTrusted)press=Date.now()},true)});
function pressed(){return Date.now()-press<=${PAGE_SCROLL_WINDOW}}
function px(value,size){var n=parseFloat(value)||0;return /%$/.test(value)?n*size/100:n}
function way(from,to,low,high,how){
if(how==="start")return from-low;
if(how==="end")return to-high;
if(how==="center")return(from+to-low-high)/2;
if(from>=low&&to<=high||from<=low&&to>=high)return 0;
if(how==="needed")return(from+to-low-high)/2;
return(from<low)===(to-from<high-low)?from-low:to-high;
}
function inside(el,block,inline,behavior){
if(!el.isConnected||!el.getClientRects().length)return;
var root=document.documentElement,own=getComputedStyle(el),r=el.getBoundingClientRect(),fixed=own.position==="fixed";
var top=r.top-px(own.scrollMarginTop),bottom=r.bottom+px(own.scrollMarginBottom),left=r.left-px(own.scrollMarginLeft),right=r.right+px(own.scrollMarginRight);
if(own.direction==="rtl")inline={start:"end",end:"start"}[inline]||inline;
for(var at=el;at&&at!==root;){
at=at.assignedSlot||at.parentElement||at.getRootNode().host;
if(!at||fixed&&at===root)return;
var css=getComputedStyle(at),view=at===root,box=view?document.scrollingElement:at;
if(fixed)continue;
fixed=css.position==="fixed";
var x=view||/auto|scroll|hidden/.test(css.overflowX),y=view||/auto|scroll|hidden/.test(css.overflowY);
if(!x&&!y||at===document.body&&getComputedStyle(root).overflowY==="visible")continue;
var edge=view?{top:0,left:0}:at.getBoundingClientRect(),w=at.clientWidth,h=at.clientHeight;
var lowY=edge.top+(view?0:at.clientTop),lowX=edge.left+(view?0:at.clientLeft),wide=box.scrollWidth-w,min=css.direction==="rtl"?-wide:0;
var dy=y?way(top,bottom,lowY+px(css.scrollPaddingTop,h),lowY+h-px(css.scrollPaddingBottom,h),block):0;
var dx=x?way(left,right,lowX+px(css.scrollPaddingLeft,w),lowX+w-px(css.scrollPaddingRight,w),inline):0;
dy=Math.max(-box.scrollTop,Math.min(dy,box.scrollHeight-h-box.scrollTop));
dx=Math.max(min-box.scrollLeft,Math.min(dx,min+wide-box.scrollLeft));
if(dx||dy)box.scrollBy({left:dx,top:dy,behavior:behavior||"auto"});
top-=dy;bottom-=dy;left-=dx;right-=dx;
}
}
function held(proto,name,make){var native=proto&&proto[name];if(native)proto[name]=function(){return pressed()?native.apply(this,arguments):make.call(this,native,arguments)}}
var element=Element.prototype;
held(element,"scrollIntoView",function(native,args){var o=args[0]===false?{block:"end"}:Object(args[0]);inside(this,o.block||"start",o.inline||"nearest",o.behavior)});
held(element,"scrollIntoViewIfNeeded",function(native,args){var how=args[0]===false?"nearest":"needed";inside(this,how,how)});
function still(native,args){
native.call(this,Object.assign({},args[0],{preventScroll:true}));
if(!(args[0]&&args[0].preventScroll)&&this.matches(":focus"))inside(this,"needed","needed");
}
[window.HTMLElement,window.SVGElement,window.MathMLElement].forEach(function(kind){held(kind&&kind.prototype,"focus",still)});
function opens(first){return function(native,args){
var was=this.inert,result;
this.inert=true;
try{result=native.apply(this,args)}finally{this.inert=was}
var to=this.autofocus?this:this.querySelector("[autofocus]")||first&&(this.querySelector("button:enabled,input:enabled:not([type=hidden]),select:enabled,textarea:enabled,a[href],summary,[contenteditable],[tabindex]")||this);
if(to&&!was)to.focus({preventScroll:true});
return result;
}}
var dialog=window.HTMLDialogElement&&HTMLDialogElement.prototype;
held(dialog,"show",opens(true));held(dialog,"showModal",opens(true));held(HTMLElement.prototype,"showPopover",opens(false));
[HTMLFormElement,HTMLInputElement,HTMLSelectElement,HTMLTextAreaElement,HTMLButtonElement,HTMLOutputElement,HTMLFieldSetElement,HTMLObjectElement].forEach(function(kind){held(kind.prototype,"reportValidity",function(){return this.checkValidity()})});
held(HTMLFormElement.prototype,"requestSubmit",function(native,args){if(this.noValidate||args[0]&&args[0].formNoValidate||this.checkValidity())native.apply(this,args)});
addEventListener("hashchange",function(){if(!pressed())port.postMessage({method:"jumped"})});
`;
