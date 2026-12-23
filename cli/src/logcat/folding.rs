//! 判断堆栈中的一行是否属于默认折叠的内部调用，规则取自 Android Studio 各插件的 `stacktrace.fold` 扩展。

use std::sync::LazyLock;

use regex::Regex;

use crate::util::regex;

const INTERNAL: &[&str] = &[
    "at com.intellij.junit3.",
    "at com.intellij.junit4.",
    "at com.intellij.junit5.",
    "at com.intellij.junit6.",
    "at com.intellij.rt.execution.",
    "at com.intellij.rt.junit.",
    "at com.jgoodies.binding.beans.ExtendedPropertyChangeSupport.firePropertyChange0(",
    "at com.sun.proxy.$Proxy",
    "at groovy.",
    "at java.awt.Component.dispatchEvent(",
    "at java.awt.Component.dispatchEventImpl(",
    "at java.awt.Component.processEvent(",
    "at java.awt.Component.processMouseEvent(",
    "at java.awt.Container.dispatchEventImpl(",
    "at java.awt.Container.processEvent(",
    "at java.awt.EventDispatchThread",
    "at java.awt.EventQueue",
    "at java.awt.LightweightDispatcher.",
    "at java.awt.Window.dispatchEventImpl(",
    "at java.awt.event.InvocationEvent.dispatch(",
    "at java.base/jdk.internal",
    "at java.rmi.",
    "at java.security.AccessControlContext$1.doIntersectionPrivilege(",
    "at java.security.AccessController.doPrivileged(",
    "at java.security.ProtectionDomain$1.doIntersectionPrivilege(",
    "at java.security.ProtectionDomain$JavaSecurityAccessImpl.doIntersectionPrivilege(",
    "at java.util.ArrayList$ArrayListSpliterator",
    "at java.util.Spliterators$",
    "at java.util.concurrent.CompletableFuture$AsyncSupply.run(",
    "at java.util.concurrent.Executors$",
    "at java.util.concurrent.FutureTask.",
    "at java.util.concurrent.ThreadPoolExecutor",
    "at java.util.stream.AbstractPipeline.copyInto(",
    "at java.util.stream.AbstractPipeline.evaluate(",
    "at java.util.stream.AbstractPipeline.wrapAndCopyInto(",
    "at java.util.stream.DistinctOps",
    "at java.util.stream.FindOps",
    "at java.util.stream.ForEachOps",
    "at java.util.stream.MatchOps",
    "at java.util.stream.ReduceOps",
    "at java.util.stream.ReferencePipeline",
    "at java.util.stream.SliceOps",
    "at java.util.stream.WhileOps",
    "at javax.swing.AbstractButton$Handler.actionPerformed(",
    "at javax.swing.AbstractButton.doClick(",
    "at javax.swing.AbstractButton.fireActionPerformed(",
    "at javax.swing.DefaultButtonModel.fireActionPerformed(",
    "at javax.swing.DefaultButtonModel.setPressed(",
    "at javax.swing.JComponent.processMouseEvent(",
    "at javax.swing.plaf.basic.BasicComboPopup$Handler.mouseReleased(",
    "at javax.swing.plaf.basic.BasicMenuItemUI",
    "at junit.framework.Assert.assert",
    "at junit.framework.Assert.fail",
    "at junit.framework.TestCase.assert",
    "at junit.framework.TestCase.run",
    "at junit.framework.TestResult",
    "at junit.framework.TestSuite.run",
    "at kotlinx.coroutines.",
    "at org.codehaus.groovy.",
    "at org.gradle.",
    "at org.junit.Assert.assert",
    "at org.junit.Assert.fail(",
    "at org.junit.Assert.failNotSame(",
    "at org.junit.Assert.failSame(",
    "at org.junit.Assert.internalArrayEquals(",
    "at org.junit.internal.ComparisonCriteria.arrayEquals(",
    "at org.junit.internal.runners.",
    "at org.junit.jupiter.",
    "at org.junit.platform.",
    "at org.junit.rules.",
    "at org.junit.runner.JUnitCore.",
    "at org.junit.runners.",
    "at org.junit.vintage.",
    "at org.mockito.internal.",
    "at org.testng.SuiteRunner.",
    "at org.testng.TestNG.run",
    "at org.testng.TestRunner.",
    "at org.testng.internal.",
    "at sun.reflect.",
    "at sun.rmi.",
    "java.lang.Thread.run(",
    "java.lang.reflect.Constructor.newInstance(",
    "java.lang.reflect.Method.invoke(",
];
const EXCLUDED: &[&str] = &[
    "at org.codehaus.groovy.runtime.DefaultGroovyMethods.",
    "at org.codehaus.groovy.runtime.DefaultGroovyMethodsSupport.",
    "at org.codehaus.groovy.vmplugin.v5.PluginDefaultGroovyMethods.",
];

/// 匹配其中任意一个子串。
fn any_of(parts: &[&str]) -> Regex {
    let parts: Vec<_> = parts.iter().map(|part| regex::escape(part)).collect();
    Regex::new(&parts.join("|")).expect("内置的规则有效")
}

pub fn is_internal(line: &str, custom: &[String]) -> bool {
    if matches(line, custom) {
        return true;
    }
    // 帧中的模块名前缀（如 java.base/）不影响匹配。
    if !line.contains('/') || !line.contains("at ") {
        return false;
    }
    let plain = regex!(r"(?-u:\b)at (?:[A-Za-z0-9_.@-]*/)+").replace(line, "at ");
    plain != line && matches(&plain, custom)
}

fn matches(line: &str, custom: &[String]) -> bool {
    static INTERNAL_PARTS: LazyLock<Regex> = LazyLock::new(|| any_of(INTERNAL));
    static EXCLUDED_PARTS: LazyLock<Regex> = LazyLock::new(|| any_of(EXCLUDED));
    (INTERNAL_PARTS.is_match(line) || custom.iter().any(|part| line.contains(part.as_str()))) && !EXCLUDED_PARTS.is_match(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_internal_lines() {
        assert!(is_internal("\tat java.lang.reflect.Method.invoke(Native Method)", &[]));
        assert!(!is_internal("\tat com.example.Main.run(Main.java:1)", &[]));
        assert!(is_internal("anything noisy here", &["noisy".into()]));
    }
}
